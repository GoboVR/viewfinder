# viewfinder-rtmp

Rust streaming library for Viewfinder (MIT). It is the only native part of the kit:
RTMP connect and handshake, FLV tags for H.264 and AAC, send, reconnect with backoff,
stream URL/key handling and stats. It never runs in the render loop.

Uses [`rml_rtmp`](https://crates.io/crates/rml_rtmp) 0.8.0 (Apache-2.0) for the RTMP
handshake, chunking and session messages. The FLV tag packing, URL/key parsing, queue,
reconnect, stats and C ABI are ours.

## C ABI (used by Unity through `DllImport("viewfinder_rtmp")`)

```
void*  vf_rtmp_create(void);
void   vf_rtmp_destroy(void* handle);
int    vf_rtmp_start(void* handle, const char* url, const char* key);
void   vf_rtmp_stop(void* handle);
int    vf_rtmp_push_video(void* handle, const uint8_t* data, size_t len, int64_t pts_us, int keyframe);
int    vf_rtmp_push_audio(void* handle, const uint8_t* data, size_t len, int64_t pts_us);
int    vf_rtmp_set_video_config(void* handle, const uint8_t* annexb_sps_pps, size_t len);
int    vf_rtmp_set_audio_config(void* handle, const uint8_t* asc, size_t len);
int    vf_rtmp_get_stats(void* handle, VfStats* out);
int    vf_rtmp_last_error(void* handle, char* buf, int len);
int    vf_rtmp_parse_url(const char* url, const char* key, char* app, int app_len, char* key_out, int key_len);
```

- `url` can be a full RTMP URL (`rtmp://server/app/streamkey`) or a base URL plus a separate key.
- Video packets can be Annex-B (MediaCodec output) or already length-prefixed; the library converts
  to AVCC and wraps the FLV video tag.
- Audio packets are raw AAC access units; set the AudioSpecificConfig once with `set_audio_config`.
- Packets are copied into a bounded queue (240 packets, about 6 s). When full, the oldest video
  packet is dropped and counted in `dropped_frames`. Pushing never blocks the caller.
- The worker thread connects, publishes, sends the config headers, waits for a keyframe, sends
  packets, and reconnects with backoff 1, 2, 4, 8, 16, 30 s.

## Status

Unit tests pass (URL parsing, FLV/AVCC tags, config records, AAC config). No live RTMP test yet;
the next step is a test pattern to a local MediaMTX server.

## Build

```
cargo test
cargo build --release                                              # desktop (later)
cargo build --release --target aarch64-linux-android               # Android arm64 (.so)
```
