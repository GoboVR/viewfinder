//! RTMP publish worker: connect + handshake, publish, send FLV tags, reconnect with backoff, stats.

use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use bytes::Bytes;
use rml_rtmp::handshake::{Handshake, HandshakeProcessResult, PeerType};
use rml_rtmp::sessions::{
    ClientSession, ClientSessionConfig, ClientSessionEvent, ClientSessionResult, PublishRequestType,
};
use rml_rtmp::time::RtmpTimestamp;

use crate::flv;
use crate::url::parse_rtmp_url;

pub const STATE_IDLE: i32 = 0;
pub const STATE_CONNECTING: i32 = 1;
pub const STATE_LIVE: i32 = 2;
pub const STATE_RECONNECTING: i32 = 3;
pub const STATE_ERROR: i32 = 4;

/// Max queued packets (about 6 s of video + audio at 720p30).
const MAX_QUEUE: usize = 240;
const BACKOFF_SECS: [u64; 6] = [1, 2, 4, 8, 16, 30];

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VfStats {
    pub state: i32,
    pub kbps: u32,
    pub fps: u32,
    pub dropped_frames: u64,
    pub frames_sent: u64,
    pub sent_bytes: u64,
    pub time_live_ms: u64,
    pub queued: u32,
}

#[derive(Clone)]
struct UrlParts {
    hostport: String,
    app: String,
    key: String,
}

enum Job {
    Video { tag: Vec<u8>, keyframe: bool, pts_ms: u64 },
    Audio { tag: Vec<u8>, pts_ms: u64 },
}

struct Inner {
    queue: VecDeque<Job>,
    video_config: Option<Vec<u8>>,
    audio_config: Option<Vec<u8>>,
    want: bool,
    url: Option<UrlParts>,
    state: i32,
    last_error: String,
    dropped: u64,
    frames_sent: u64,
    sent_bytes: u64,
    live_since: Option<Instant>,
    live_accum_ms: u64,
    win_start: Instant,
    win_bytes: u64,
    win_frames: u64,
    kbps: u32,
    fps: u32,
}

pub struct StreamHandle {
    shared: Arc<(Mutex<Inner>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl StreamHandle {
    pub fn new() -> Self {
        let inner = Inner {
            queue: VecDeque::new(),
            video_config: None,
            audio_config: None,
            want: false,
            url: None,
            state: STATE_IDLE,
            last_error: String::new(),
            dropped: 0,
            frames_sent: 0,
            sent_bytes: 0,
            live_since: None,
            live_accum_ms: 0,
            win_start: Instant::now(),
            win_bytes: 0,
            win_frames: 0,
            kbps: 0,
            fps: 0,
        };
        let shared = Arc::new((Mutex::new(inner), Condvar::new()));
        let s2 = shared.clone();
        let thread = thread::Builder::new()
            .name("vf-rtmp".into())
            .spawn(move || worker(s2))
            .ok();
        StreamHandle { shared, thread }
    }

    pub fn start(&self, url: &str, key: &str) -> i32 {
        let parsed = match parse_rtmp_url(url, key) {
            Ok(p) => p,
            Err(e) => {
                let (lock, _) = &*self.shared;
                let mut g = lock.lock().unwrap();
                g.state = STATE_ERROR;
                g.last_error = e;
                g.want = false;
                return -1;
            }
        };
        let (lock, cv) = &*self.shared;
        let mut g = lock.lock().unwrap();
        g.url = Some(UrlParts {
            hostport: format!("{}:{}", parsed.host, parsed.port),
            app: parsed.app,
            key: parsed.stream_key,
        });
        g.queue.clear();
        g.state = STATE_CONNECTING;
        g.last_error.clear();
        g.live_accum_ms = 0;
        g.live_since = None;
        g.dropped = 0;
        g.frames_sent = 0;
        g.sent_bytes = 0;
        g.win_bytes = 0;
        g.win_frames = 0;
        g.win_start = Instant::now();
        g.kbps = 0;
        g.fps = 0;
        g.want = true;
        cv.notify_all();
        0
    }

    pub fn stop(&self) {
        let (lock, cv) = &*self.shared;
        let mut g = lock.lock().unwrap();
        g.want = false;
        g.queue.clear();
        cv.notify_all();
    }

    pub fn push_video(&self, annexb: &[u8], pts_us: i64, keyframe: bool) -> i32 {
        let avcc = flv::annexb_to_avcc(annexb);
        let tag = flv::video_tag(&avcc, keyframe, 0);
        self.push(Job::Video {
            tag,
            keyframe,
            pts_ms: (pts_us.max(0) as u64) / 1000,
        })
    }

    pub fn push_audio(&self, aac: &[u8], pts_us: i64) -> i32 {
        let tag = flv::audio_tag(aac);
        self.push(Job::Audio {
            tag,
            pts_ms: (pts_us.max(0) as u64) / 1000,
        })
    }

    pub fn set_video_config(&self, annexb_sps_pps: &[u8]) -> i32 {
        match flv::avc_config_record(annexb_sps_pps) {
            Some(rec) => {
                let (lock, _) = &*self.shared;
                lock.lock().unwrap().video_config = Some(rec);
                0
            }
            None => -1,
        }
    }

    pub fn set_audio_config(&self, asc: &[u8]) -> i32 {
        if asc.is_empty() {
            return -1;
        }
        let (lock, _) = &*self.shared;
        lock.lock().unwrap().audio_config = Some(asc.to_vec());
        0
    }

    fn push(&self, job: Job) -> i32 {
        let (lock, _) = &*self.shared;
        let mut g = lock.lock().unwrap();
        while g.queue.len() >= MAX_QUEUE {
            if let Some(pos) = g.queue.iter().position(|j| matches!(j, Job::Video { .. })) {
                g.queue.remove(pos);
            } else {
                g.queue.pop_front();
            }
            g.dropped += 1;
        }
        g.queue.push_back(job);
        0
    }

    pub fn stats(&self) -> VfStats {
        let (lock, _) = &*self.shared;
        let g = lock.lock().unwrap();
        let live_ms = g.live_accum_ms
            + g.live_since.map(|t| t.elapsed().as_millis() as u64).unwrap_or(0);
        VfStats {
            state: g.state,
            kbps: g.kbps,
            fps: g.fps,
            dropped_frames: g.dropped,
            frames_sent: g.frames_sent,
            sent_bytes: g.sent_bytes,
            time_live_ms: live_ms,
            queued: g.queue.len() as u32,
        }
    }

    pub fn last_error(&self) -> String {
        let (lock, _) = &*self.shared;
        lock.lock().unwrap().last_error.clone()
    }
}

impl Default for StreamHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for StreamHandle {
    fn drop(&mut self) {
        self.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn set_state(shared: &Arc<(Mutex<Inner>, Condvar)>, state: i32, err: Option<String>) {
    let (lock, _) = &**shared;
    let mut g = lock.lock().unwrap();
    if let Some(t) = g.live_since.take() {
        g.live_accum_ms += t.elapsed().as_millis() as u64;
    }
    g.state = state;
    if let Some(e) = err {
        g.last_error = e;
    }
}

fn want_running(shared: &Arc<(Mutex<Inner>, Condvar)>) -> bool {
    let (lock, _) = &**shared;
    lock.lock().unwrap().want
}

fn update_stats(shared: &Arc<(Mutex<Inner>, Condvar)>) {
    let (lock, _) = &**shared;
    let mut g = lock.lock().unwrap();
    let elapsed = g.win_start.elapsed();
    if elapsed >= Duration::from_secs(1) {
        let secs = elapsed.as_secs_f64();
        g.kbps = ((g.win_bytes as f64 * 8.0) / secs / 1000.0) as u32;
        g.fps = (g.win_frames as f64 / secs) as u32;
        g.win_bytes = 0;
        g.win_frames = 0;
        g.win_start = Instant::now();
    }
}

fn worker(shared: Arc<(Mutex<Inner>, Condvar)>) {
    loop {
        // Wait until someone asks to stream.
        {
            let (lock, cv) = &*shared;
            let mut g = lock.lock().unwrap();
            while !g.want {
                if g.state != STATE_IDLE {
                    g.state = STATE_IDLE;
                }
                g = cv.wait(g).unwrap();
            }
        }

        let mut backoff_idx = 0usize;
        loop {
            if !want_running(&shared) {
                break;
            }
            let was_live = {
                let (lock, _) = &*shared;
                lock.lock().unwrap().state == STATE_LIVE
            };
            set_state(&shared, if was_live { STATE_RECONNECTING } else { STATE_CONNECTING }, None);
            match connect_and_publish(&shared) {
                Ok(()) => {
                    // Connection ended or stopped; reconnect fast if still wanted.
                    backoff_idx = 0;
                    set_state(&shared, STATE_RECONNECTING, Some("connection closed".into()));
                }
                Err(e) => {
                    set_state(&shared, STATE_RECONNECTING, Some(e));
                }
            }
            if !want_running(&shared) {
                break;
            }
            let wait = BACKOFF_SECS[backoff_idx.min(BACKOFF_SECS.len() - 1)];
            backoff_idx += 1;
            let deadline = Instant::now() + Duration::from_secs(wait);
            while Instant::now() < deadline {
                if !want_running(&shared) {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
        set_state(&shared, STATE_IDLE, None);
        // Mark any remaining error for the user only if it was not a normal stop.
    }
}

fn send_outbound(
    stream: &mut TcpStream,
    results: Vec<ClientSessionResult>,
    events: &mut Vec<ClientSessionEvent>,
) -> Result<(), String> {
    for r in results {
        match r {
            ClientSessionResult::OutboundResponse(packet) => {
                stream
                    .write_all(&packet.bytes)
                    .map_err(|e| format!("send error: {}", e))?;
            }
            ClientSessionResult::RaisedEvent(ev) => events.push(ev),
            ClientSessionResult::UnhandleableMessageReceived(_) => {}
        }
    }
    Ok(())
}

fn drain_inbound(
    stream: &mut TcpStream,
    session: &mut ClientSession,
    events: &mut Vec<ClientSessionEvent>,
) -> Result<(), String> {
    let mut buf = [0u8; 4096];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => return Err("server closed the connection".into()),
            Ok(n) => {
                let results = session
                    .handle_input(&buf[..n])
                    .map_err(|e| format!("RTMP parse error: {:?}", e))?;
                send_outbound(stream, results, events)?;
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => return Ok(()),
            Err(e) => return Err(format!("read error: {}", e)),
        }
    }
}

fn send_media(
    stream: &mut TcpStream,
    session: &mut ClientSession,
    tag: &[u8],
    is_audio: bool,
    ts_ms: u32,
    shared: &Arc<(Mutex<Inner>, Condvar)>,
) -> Result<(), String> {
    let ts = RtmpTimestamp::new(ts_ms);
    let data = Bytes::copy_from_slice(tag);
    let res = if is_audio {
        session.publish_audio_data(data, ts, true)
    } else {
        session.publish_video_data(data, ts, true)
    }
    .map_err(|e| format!("publish error: {:?}", e))?;

    match res {
        ClientSessionResult::OutboundResponse(packet) => {
            stream
                .write_all(&packet.bytes)
                .map_err(|e| format!("send error: {}", e))?;
            let (lock, _) = &**shared;
            let mut g = lock.lock().unwrap();
            g.sent_bytes += packet.bytes.len() as u64;
            g.win_bytes += packet.bytes.len() as u64;
            if !is_audio {
                g.frames_sent += 1;
                g.win_frames += 1;
            }
        }
        ClientSessionResult::RaisedEvent(_) | ClientSessionResult::UnhandleableMessageReceived(_) => {}
    }
    Ok(())
}

fn connect_and_publish(shared: &Arc<(Mutex<Inner>, Condvar)>) -> Result<(), String> {
    let parts = {
        let (lock, _) = &**shared;
        lock.lock().unwrap().url.clone()
    }
    .ok_or_else(|| "stream not configured".to_string())?;

    let addr = parts
        .hostport
        .to_socket_addrs()
        .map_err(|e| format!("cannot resolve server: {}", e))?
        .next()
        .ok_or_else(|| "cannot resolve server address".to_string())?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
        .map_err(|e| format!("connect failed: {}", e))?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(20)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    // Handshake.
    let mut handshake = Handshake::new(PeerType::Client);
    let c0c1 = handshake
        .generate_outbound_p0_and_p1()
        .map_err(|e| format!("handshake: {:?}", e))?;
    stream.write_all(&c0c1).map_err(|e| format!("handshake send: {}", e))?;
    let mut remaining: Vec<u8>;
    let mut hs_buf = [0u8; 4096];
    let hs_deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if Instant::now() > hs_deadline {
            return Err("handshake timeout".into());
        }
        match stream.read(&mut hs_buf) {
            Ok(0) => return Err("server closed during handshake".into()),
            Ok(n) => match handshake
                .process_bytes(&hs_buf[..n])
                .map_err(|e| format!("handshake: {:?}", e))?
            {
                HandshakeProcessResult::InProgress { response_bytes } => {
                    if !response_bytes.is_empty() {
                        stream
                            .write_all(&response_bytes)
                            .map_err(|e| format!("handshake send: {}", e))?;
                    }
                }
                HandshakeProcessResult::Completed {
                    response_bytes,
                    remaining_bytes,
                } => {
                    if !response_bytes.is_empty() {
                        stream
                            .write_all(&response_bytes)
                            .map_err(|e| format!("handshake send: {}", e))?;
                    }
                    remaining = remaining_bytes;
                    break;
                }
            },
            Err(e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => continue,
            Err(e) => return Err(format!("handshake read: {}", e)),
        }
    }

    // Session.
    let mut config = ClientSessionConfig::new();
    config.chunk_size = 4096;
    config.tc_url = Some(format!("rtmp://{}/{}", parts.hostport, parts.app));
    let (mut session, initial_results) =
        ClientSession::new(config).map_err(|e| format!("session: {:?}", e))?;
    let mut events: Vec<ClientSessionEvent> = Vec::new();
    send_outbound(&mut stream, initial_results, &mut events)?;

    if !remaining.is_empty() {
        let results = session
            .handle_input(&remaining)
            .map_err(|e| format!("RTMP parse error: {:?}", e))?;
        send_outbound(&mut stream, results, &mut events)?;
    }

    let res = session
        .request_connection(parts.app.clone())
        .map_err(|e| format!("connect request: {:?}", e))?;
    send_outbound(&mut stream, vec![res], &mut events)?;

    // Wait for connection accepted.
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if !want_running(shared) {
            return Err("stopped".into());
        }
        if events.iter().any(|e| matches!(e, ClientSessionEvent::ConnectionRequestAccepted)) {
            break;
        }
        if let Some(ClientSessionEvent::ConnectionRequestRejected { description }) =
            events.iter().find(|e| matches!(e, ClientSessionEvent::ConnectionRequestRejected { .. }))
        {
            return Err(format!("server rejected connect: {}", description));
        }
        if Instant::now() > deadline {
            return Err("no answer from server (connect timeout)".into());
        }
        drain_inbound(&mut stream, &mut session, &mut events)?;
        thread::sleep(Duration::from_millis(5));
    }
    events.clear();

    let res = session
        .request_publishing(parts.key.clone(), PublishRequestType::Live)
        .map_err(|e| format!("publish request: {:?}", e))?;
    send_outbound(&mut stream, vec![res], &mut events)?;

    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if !want_running(shared) {
            return Err("stopped".into());
        }
        if events.iter().any(|e| matches!(e, ClientSessionEvent::PublishRequestAccepted)) {
            break;
        }
        if Instant::now() > deadline {
            return Err("server did not accept publish (check URL and key)".into());
        }
        drain_inbound(&mut stream, &mut session, &mut events)?;
        thread::sleep(Duration::from_millis(5));
    }
    events.clear();

    // Live.
    {
        let (lock, _) = &**shared;
        let mut g = lock.lock().unwrap();
        g.state = STATE_LIVE;
        g.live_since = Some(Instant::now());
        g.last_error.clear();
    }

    // Send config headers first (video then audio).
    let (vcfg, acfg) = {
        let (lock, _) = &**shared;
        let g = lock.lock().unwrap();
        (
            g.video_config.as_ref().map(|r| flv::avc_config_tag(r)),
            g.audio_config.as_ref().map(|a| flv::aac_config_tag(a)),
        )
    };
    if let Some(tag) = vcfg {
        send_media(&mut stream, &mut session, &tag, false, 0, shared)?;
    }
    if let Some(tag) = acfg {
        send_media(&mut stream, &mut session, &tag, true, 0, shared)?;
    }

    let mut base_pts: Option<u64> = None;
    let mut waiting_keyframe = true;

    loop {
        if !want_running(shared) {
            let _ = session.stop_publishing();
            return Err("stopped".into());
        }
        let job = {
            let (lock, _) = &**shared;
            lock.lock().unwrap().queue.pop_front()
        };
        let had_job = job.is_some();
        if let Some(job) = job {
            match job {
                Job::Video { tag, keyframe, pts_ms } => {
                    if waiting_keyframe {
                        if !keyframe {
                            let (lock, _) = &**shared;
                            lock.lock().unwrap().dropped += 1;
                            continue;
                        }
                        waiting_keyframe = false;
                    }
                    let base = *base_pts.get_or_insert(pts_ms);
                    let ts = pts_ms.saturating_sub(base) as u32;
                    send_media(&mut stream, &mut session, &tag, false, ts, shared)?;
                }
                Job::Audio { tag, pts_ms } => {
                    let base = *base_pts.get_or_insert(pts_ms);
                    let ts = pts_ms.saturating_sub(base) as u32;
                    send_media(&mut stream, &mut session, &tag, true, ts, shared)?;
                }
            }
        }
        drain_inbound(&mut stream, &mut session, &mut events)?;
        if !events.is_empty() {
            events.clear();
        }
        if !had_job {
            thread::sleep(Duration::from_millis(4));
        }
        update_stats(shared);
    }
}
