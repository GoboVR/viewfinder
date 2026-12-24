# Viewfinder: design spec

Version 0.1 (draft), 2026-12-24.

## 1. Goal

Give Unity VR game developers an easy camera kit for Meta Quest (PC VR later).
A developer adds one prefab and one component and gets photo, clips, a rolling Recap buffer and RTMP live
streaming. Players get a simple camera tablet with big buttons, plain icons and simple English labels.

The kit is independent. It uses no LIV SDK, no GorillaShirts code, no code from repos without a permissive
license, and no Meta account or game key.

## 2. Hard rules

1. **No tracking, no analytics, no account, no game key, no forced logo, no data sent out.**
   The only network connection is the RTMP server the player enters (URL and key).
2. **Nothing is written to storage until the player saves something.** The Recap buffer lives in RAM only.
3. **One encoder pipeline** serves live view, clips, the stream and Recap.
4. **The camera renders and encodes only while the camera is on.** Closing the tablet stops the camera and the
   encoder.
5. **Hardware encoding only** on Quest (Android MediaCodec), not CPU encoding.
6. **Rust is for the streaming side only.** RTMP handshake, FLV muxing, send, reconnect, URL/key handling,
   basic stats, and audio resample/mix if useful. Rust is never in the render loop.
7. MIT license for the whole repo.

## 3. Targets and defaults

| Item | Default | Options / notes |
|---|---|---|
| Target device | Meta Quest 3 (Quest 2 best effort) | Android arm64, Unity 6000.3 |
| Resolution | 1280x720 | 1280x720, 1920x1080 (shows a heat warning) |
| Frame rate | 30 fps | fixed 30 fps in v1 |
| Video bitrate | 4 Mbps | 1 to 12 Mbps |
| Video | H.264 (AVC), MediaCodec hardware encoder | Baseline profile for wide player support; keyframe every 1 s (2 s max) |
| Audio | AAC-LC, 44.1 kHz, stereo, 128 kbps | MediaCodec encoder; mic first, game audio after |
| Recap length | 30 s | 15 s, 30 s, 60 s |
| Photo format | PNG, 1280x720 (matches capture size) | saved to the Quest gallery |
| Clip format | MP4 (H.264 + AAC) | saved to the Quest gallery |

Heat guard: when the player picks 1080p, the tablet shows a warning ("1080p can make the headset hot. Use 720p
for long sessions.") and keeps the choice in memory. The kit stops the encoder when the camera is off.

## 4. System parts

```
                 +---------------------------------------------+
 Unity scene --> |  CaptureCamera (mono, 720p or 1080p, 30 fps) |
                 |  -> RenderTexture (capture)                  |
                 +----------------------+----------------------+
                                        | frames (GPU)
                 +----------------------v----------------------+
                 |  Single Encoder (Android MediaCodec, surface)|
                 |  H.264  +  Audio AAC (mic / game mix)        |
                 +----+------------------+------------------+-----+
                      | packets          | packets          | packets
                      v                  v                  v
              Photo PNG readback   Fan-out bus         Audio packets
              (from capture RT)         |                  |
                     +------------------+------------------+
                     |                  |                  |
                     v                  v                  v
             Clip writer        Recap ring buffer     C# -> Rust queue
             (MediaMuxer ->     (last 60 s in RAM,   (native thread)
              MediaStore)        keyframes listed)          |
                                    |                       v
                                    v              libviewfinder_rtmp.so
                              Save Recap ->      RTMP connect, FLV mux,
                              Clip writer        send, reconnect, stats
```

### 4.1 Capture camera

- A dedicated mono camera renders the game view into a `RenderTexture` at the capture size and 30 fps.
  It copies the main stereo camera's pose and field of view, so the tablet shows what the player sees.
- The capture camera is enabled only while the camera is on.
- The live preview on the tablet shows this texture. (Optional later: move the view to one eye.)

### 4.2 Encoder (C# + Android MediaCodec)

- One `MediaCodec` video encoder (`video/avc`) with **surface input**. The capture texture is blitted into the
  encoder input `Surface` with a `CommandBuffer` each frame, so frames never touch the CPU on the video path.
- Configure: size, 30 fps, bitrate, CBR (or VBR with a CBR-like fill), I-frame interval 1 s, Baseline profile,
  `KEY_COLOR_FORMAT` not needed with surface input.
- Output: one `EncodedPacket` per access unit: `{ data, ptsUs, dtsUs, isKeyFrame, isConfig }`.
  SPS/PPS come from `BUFFER_FLAG_CODEC_CONFIG` and are stored once for the muxer and the stream.
- The encoder runs only while the camera is on. `StartCamera()` prepares and starts it; `StopCamera()` flushes,
  stops and releases it, and clears the ring buffer.
- If the encoder cannot be created or the device is in thermal shutdown, report a clear error on the tablet
  and fall back to photo-only.

### 4.3 Fan-out bus

Every video packet goes to these consumers, on one encoder thread:

1. **Clip writer** (when recording a clip).
2. **Recap ring buffer** (always, while the camera is on).
3. **Stream queue** (when streaming, through the C# -> Rust thread-safe queue).
4. **Recap save** (when saving, as a reader from the ring buffer).

Audio packets (AAC) go to the same consumers through one audio path, so clip audio, Recap audio and stream
audio never drift apart: every consumer stamps time from the encoder's `ptsUs`.

### 4.4 Clip writer

- Uses Android `MediaMuxer` to write an MP4 into a temp file in app cache, then copies it into the shared
  gallery with `MediaStore` (`Movies/Viewfinder`), and deletes the temp file.
- Writes SPS/PPS (`csd-0`) and the AAC config (`csd-0`) first. Starts a new muxer track at the first keyframe
  so every clip is playable from its first frame.
- On error (storage full, muxer failure), show "Could not save clip" on the tablet and keep the camera on.

### 4.5 Recap ring buffer

- Holds encoded H.264 access units and AAC packets for the last `maxRecapLength` (60 s) in RAM.
- Each entry: bytes, `ptsUs`, `dtsUs`, `isKeyFrame`, kind (video/audio).
- Memory bound: at the top settings (12 Mbps video + 128 kbps audio, 60 s) this is about 91 MB. At the default
  (4 Mbps, 60 s) it is about 31 MB. The ring buffer never grows past the bound; old entries are dropped.
- Index of video keyframes lets **Save Recap** find the keyframe nearest to `now - recapLength` and start
  writing from that keyframe (so the clip is at most one keyframe interval longer than requested, never
  shorter than the stream allows, and always starts on a keyframe).
- Copy from the ring buffer to a temp MP4 with the same writer as clips, then to the gallery.
- Nothing is written to disk before the player presses Save Recap.
- While the buffer is still filling (camera on for less than the recap length), Save Recap writes what is
  there and the tablet says "Saved 12 s recap".

### 4.6 Photo

- Press the shutter: copy the current capture texture to a temporary texture (or use `AsyncGPUReadback`),
  encode to PNG on a worker thread, then insert into the gallery with `MediaStore` (`Pictures/Viewfinder`).
- Photo works while recording, streaming or idle (camera on). It does not stop the encoder.
- Feedback: a short shutter flash and "Photo saved" on the tablet.

### 4.7 Audio

- **Mic first:** Android `AudioRecord` (or Unity mic) -> AAC via MediaCodec (`audio/mp4a-latm`, 44.1 kHz
  stereo, 128 kbps), one packet every ~23 ms.
- **Game audio after:** mix Unity's audio output (e.g. `OnAudioFilterRead` on a dedicated listener) with the
  mic. The mix (or resample) can be done in Rust if it is cleaner there.
- Audio and video share the encoder clock (`ptsUs`) so clips and streams stay in sync.
- Mic permission (`RECORD_AUDIO`) is asked on first use of record, stream or recap. Photo does not need it.

### 4.8 Live stream (Rust library)

Native library `libviewfinder_rtmp.so` (Android arm64 first, desktop later) with a small C ABI for
`DllImport` in C#.

C ABI (draft):

```
vf_rtmp_create() -> handle
vf_rtmp_destroy(handle)
vf_rtmp_start(handle, url, key) -> int      // validate + start connect thread, non-blocking
vf_rtmp_stop(handle)                         // graceful close, non-blocking
vf_rtmp_push_video(handle, data, len, pts_us, dts_us, keyframe) // copies into bounded queue
vf_rtmp_push_audio(handle, data, len, pts_us)
vf_rtmp_set_video_config(handle, sps_pps, len)  // AVCDecoderConfigurationRecord
vf_rtmp_set_audio_config(handle, aac_config, len)
vf_rtmp_get_stats(handle, vf_stats*)         // state, kbps, fps, dropped, sent bytes, time, last error
vf_rtmp_parse_url(url_in, ...) / vf_rtmp_free_url(...)  // split server/app/stream key
```

- **URL and key handling:** accept a full RTMP URL (`rtmp://server/app/streamkey`, e.g. Twitch
  `rtmp://live.twitch.tv/app/<key>`, YouTube `rtmp://a.rtmp.youtube.com/live2/<key>`). The player pastes the
  URL and key once. The kit splits it into server, app and stream name; it also accepts a base URL plus a
  separate key field. Saved locally on the device only (Unity `PlayerPrefs` / Android SharedPreferences).
  Never logged, never sent anywhere except the stream server.
- **RTMP client:** C0/C1/C2 handshake, connect, createStream, publish (live), chunk stream with chunk size
  4096, window ack size, set peer bandwidth. Evaluate `rml_rtmp` first; if it is not usable (license, size,
  no arm64 Android build, reconnect control), write the small client in Rust.
- **FLV muxing:** FLV header, AVC sequence header (from SPS/PPS) and AAC sequence header (from AudioSpecificConfig),
  then video tag (AVCC: length-prefixed NAL units) and audio tag (raw AAC) per packet, with correct composition
  time offsets for H.264.
- **Send:** a worker thread owns the connection. C# pushes packets into a bounded queue (default 4 s of media,
  drop oldest video packets first, never block the encoder or render loop). One reconnect loop with
  exponential backoff (1, 2, 4, 8, 16, 30 s, 30 s cap). On reconnect, resend the config headers and wait for the
  next keyframe before sending video.
- **Stats:** state (idle, connecting, live, reconnecting, error), current kbps (1 s window), dropped frames,
  frames sent, time live, last error text. The tablet shows kbps, dropped frames and time.
- **No other network use:** no telemetry, no DNS lookups other than the stream server host, no HTTP calls.

## 5. C# API (draft)

```csharp
public class ViewfinderCamera : MonoBehaviour {
    public void StartCamera();
    public void StopCamera();
    public bool SavePhoto();                      // true if a photo was queued
    public void StartClip();
    public void StopClip();
    public void SaveRecap();                      // writes the last RecapLength seconds
    public void StartStream(string url, string key);  // or StartStream(string fullUrl)
    public void StopStream();
    public void SetResolution(int width, int height); // 1280x720 or 1920x1080
    public void SetBitrate(int bitsPerSecond);    // 1_000_000 .. 12_000_000
    public void SetRecapSeconds(int seconds);     // 15, 30 or 60
    public ViewfinderState State { get; }         // for your own UI
}
```

- Three-line developer setup: import package, add `ViewfinderCamera` prefab, call `StartCamera()`.
- The prefab includes the tablet UI. Games can hide the tablet and use the API from their own UI.
- All calls are safe from the Unity main thread. The API validates values and returns a clear error string
  for the tablet ("Bitrate must be 1 to 12 Mbps").

## 6. Player tablet UI

- A floating handheld tablet model with a live preview and large buttons (at least 6 cm wide in VR), each with
  an icon and a simple English label: **Photo**, **Record**, **Save Recap**, **Stream**, **Settings**.
- States are obvious: Record turns into **Stop** with a red dot and a timer; Stream shows "Connecting…",
  "Live 1200 kbps · 0 dropped · 0:42", or "Stream error: check URL and key".
- Toasts: "Photo saved", "Clip saved (18 s)", "Saved recap (30 s)", "Could not save clip".
- Settings page: resolution (720p / 1080p with heat warning), bitrate slider, recap length (15 / 30 / 60),
  stream URL and key fields (with paste support on Quest), and a "Forget stream key" button.
- The tablet can be shown/hidden with a controller button by the game (API), and follows the hand or the world
  like a normal VR prop.

## 7. Repo layout

```
README.md
LICENSE
docs/SPEC.md
unity/Packages/com.gobovr.viewfinder/     UPM package
  package.json
  Runtime/                                ViewfinderCamera, Encoder, ClipWriter, RecapBuffer, Stream, Tablet UI
  Runtime/Android/                        MediaCodec/MediaMuxer/MediaStore bridge
  Shaders/                                Blit/encode shader
  Samples~/QuestCameraTest/               sample scene
rust/viewfinder-rtmp/                     crate cdylib + C ABI
  src/lib.rs, src/rtmp/, src/flv/, src/stats.rs, src/audio.rs
  cargo config for arm64-linux-android
```

## 8. Testing plan

1. **Unity 6 test project (first):** on a Quest 3, render a texture, encode with MediaCodec, save a 10 s clip,
   take a photo. This is the main risk and comes before the nicer UI.
2. **Rust RTMP:** stream a test pattern to a local MediaMTX RTMP server, check it plays in ffplay/VLC. Then
   test Twitch/YouTube if keys are available.
3. **Audio:** mic clip and stream audio sync; then game audio mix.
4. **Tablet prefab and UI:** all buttons on the Quest 3; pasted stream URL and key remembered across restart.
5. **Recap:** 15/30/60 s, keyframe alignment, buffer still filling, memory bound.
6. **Limits:** 1080p heat warning, camera off stops the encoder, storage-full error, stream reconnect after
   network drop.

## 9. Open questions

- Capture source: mono copy of the main camera view (planned) or one eye of the stereo render?
- Clip save: `MediaMuxer` in C#/Java bridge (planned) or reuse the Rust muxer for MP4 too?
- Quest gallery visibility: check `MediaStore` `Movies/Viewfinder` and `Pictures/Viewfinder` show in the Quest
  gallery app on current Horizon OS.
- `rml_rtmp` viability for arm64 Android; fallback is a small own client.
- 1080p on Quest 3: stable bitrate and thermal behavior in long sessions.
