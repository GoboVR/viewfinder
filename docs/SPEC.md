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
8. **Other libraries are allowed.** The kit can use other open-source libraries when they help, for example
   FFmpeg for test tools or audio/video helpers, `rml_rtmp` for RTMP, or Unity packages. Rules: use a
   permissive license (MIT, BSD, Apache-2.0) where possible; an LGPL library such as an LGPL build of FFmpeg
   is fine as an optional part if its license terms are kept and it can be replaced; no GPL/AGPL code in the
   MIT core unless it is an optional add-on with a clear note. Keep the license text and notices of every
   library, and note each one in the README. Do not use LIV SDK, GorillaShirts or other code without a
   permissive license.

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

## 5. Zero-code setup

A developer who does not write code must be able to install the kit and use it.

1. Import the package `com.gobovr.viewfinder` (UPM git URL or a `.unitypackage` release).
2. Drag the `ViewfinderCamera` prefab into the scene. No references to wire: the kit finds the XR camera
   and XR origin at runtime (or in the editor window, if the user wants to pick them).
3. Use the editor settings window **Tools > Viewfinder > Settings** to set every option and save it into the
   prefab / scene.

A `Tools > Viewfinder > Add Camera To Scene` menu item does steps 2 and 3 in one click. The kit creates a
build settings entry for the sample scene and asks for the Android permissions at build time
(automatic `AndroidManifest` post-processor adds `RECORD_AUDIO` and `INTERNET` only when missing).

### 5.1 Editor settings window

A normal Unity editor window (`EditorWindow`, IMGUI or UI Toolkit) with these rows:

- Resolution: 720p (default) / 1080p (with a note about heat and a warning shown to players).
- Bitrate: slider 1 to 12 Mbps (default 4).
- Recap length: 15 / 30 / 60 s (default 30).
- Spawn button: button choice (X default, Y, A, B, menu, grip, trigger), hand (left/right), and a checkbox
  to turn the spawn button off.
- Tablet mode: follows the hand or stays in the world; tablet scale.
- Look and feel (skin): a skin picker with presets (Classic Dark, Light, and your own), accent color per state
  (idle, recording, recap, live), corner radius, background opacity, control layout (tablet, hand camera,
  minimal bar), and optional custom tablet model prefab, button icons, font and label text. See 7.2.
- Keyboard/mouse test keys for the editor (default F9 = spawn tablet, F10 = photo, F11 = clip).
- Stream URL and key fields (left empty by default; the player can also enter them on the tablet).
- "Apply to prefab" and "Apply to scene" buttons, plus "Revert".
- A "Check setup" line: XR camera found, Android arm64 target, Rust library present.

The window changes the `ViewfinderCamera` fields (serialized settings object), so the scene and prefab keep
the settings. No code is needed for any option.

### 5.2 Spawn button

- The player presses a chosen controller button (default **X** on the left controller) to spawn the camera
  tablet and bring it to the player's hand (about 35 cm in front of the chest, held in the hand pose).
- If the tablet is already spawned but hidden, the button shows it.
- If the tablet is spawned but far from the player (for example left somewhere), a second press brings it
  back to the player. The button toggles: hidden -> in hand -> in hand (re-grabbed). The tablet has a small
  "put away" button or the game can call `HideTablet()`.
- Input is read with the Unity Input System when present, else the legacy `UnityEngine.XR.InputDevices`.
  No input action asset is needed. The button is in the settings window, so the developer never edits input
  code. Keyboard test keys work in the editor.
- On spawn the camera starts (`StartCamera()`) and the encoder starts. When the tablet is put away, the
  camera and encoder stop.

## 6. C# API (draft)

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
    public void ToggleTablet();                   // same as the spawn button
    public void ShowTablet();
    public void HideTablet();                     // puts the tablet away, stops camera
    public void SetResolution(int width, int height); // 1280x720 or 1920x1080
    public void SetBitrate(int bitsPerSecond);    // 1_000_000 .. 12_000_000
    public void SetRecapSeconds(int seconds);     // 15, 30 or 60
    public ViewfinderState State { get; }         // for your own UI
    public ViewfinderSkin Skin { get; set; }      // look and feel; SetSkin(skin) at runtime
}
```

- The C# API is optional. The prefab and the settings window do everything without code.
- The prefab includes the tablet UI. Games can hide the tablet and use the API from their own UI.
- All calls are safe from the Unity main thread. The API validates values and returns a clear error string
  for the tablet ("Bitrate must be 1 to 12 Mbps").

## 7. Player tablet UI

### 7.1 Look: close to the LIV feel, our own design

The tablet should look and feel close to what players know from the liv-style VR camera panels: a dark,
rounded, floating control panel with a live preview and big round buttons. It is our own original art and
layout. We do **not** copy LIV assets, fonts, icons, code, logo or the LIV name, and we do not show a forced
logo.

- **Shape:** a slightly curved, thin floating panel about 22 x 14 cm in VR, with rounded corners, a dark
  charcoal glass background (about 80% opaque), a soft edge highlight and a light shadow. The live preview
  fills the top part with the same rounded corners.
- **Preview:** the live capture texture, with a thin border that changes color with state. A small dark
  status pill sits at the top left of the preview: a red dot and timer while recording, a live dot and time
  while streaming, or the mode name when idle. Top right shows `720p · 30` or `1080p · 30`.
- **Bottom bar:** a row of large round buttons (at least 5 cm in VR) with a plain icon and a simple English
  label under the preview. The main button is the biggest (about 7 cm) and sits in the center. Mode buttons:
  **Photo**, **Record**, **Save Recap**, **Stream**; a smaller **Settings** gear and **Put away** button sit
  at the right end. Active buttons glow in the accent color for that state.
- **Colors:** light gray-white accent when idle, red when recording, amber when saving a Recap, blue-green
  when live, blue for connecting, amber warning for heat or errors. Big, high-contrast icons and labels.
- **States are obvious:** Record turns into **Stop** with a red ring; Stream shows "Connecting…",
  "Live 1200 kbps · 0 dropped · 0:42", or "Stream error: check URL and key". A thin progress ring around
  the Recap button shows how full the buffer is (up to the recap length).
- **Toasts:** short rounded pills slide in just above the buttons: "Photo saved", "Clip saved (18 s)",
  "Saved recap (30 s)", "Could not save clip".
- **Settings page:** slides over the preview with large rows and big sliders: resolution (720p / 1080p with
  heat warning), bitrate slider, recap length (15 / 30 / 60), stream URL and key fields (with paste support
  on Quest), and a "Forget stream key" button. A Back arrow returns to the camera page.
- **Motion:** light and quick (about 150 ms fade/scale on press, soft haptic tick on Quest controller). No
  heavy animation, because the encoder runs at the same time.
- **Assets:** original icons and simple shapes drawn as vector sprites or TMP icons inside the package.
  No external brand assets, no trademarked names.

### 7.2 Skins: the developer can change the look and feel

The kit is the camera engine and a default skin on top. The look is data, not code. Any game can give the
tablet its own model, colors and icons and still use the same buttons and functions, like a game that has
its own camera prop but the same liv-style controls.

- **Skin asset:** a `ViewfinderSkin` ScriptableObject holds: panel model prefab (or default flat panel),
  screen material and shader, background color and opacity, accent colors per state, icon sprites or TMP
  icons, font, label text overrides, button size and layout preset, toast style, haptics on/off and sound
  clips, and an optional brand name shown in the status pill (empty by default; no forced logo).
- **One field in the component:** `ViewfinderCamera.skin` (or "Skin" in the editor settings window). Drop in
  a skin asset, or press "New skin" in the window. All UI elements read from the skin at spawn, so the
  developer changes no code and no prefab by hand.
- **Model swap:** the skin can point at any prefab with a screen mesh (a name tag, a camcorder, a phone, a
  retro camera). The kit fits the world-space canvas to the mesh named `Screen` (or any renderer the skin
  marks as the screen) and keeps the same buttons and preview. Colliders are added to the model for grab.
- **Layout presets:** `Tablet` (default panel, preview on top, bottom button row), `HandCam` (smaller, preview
  fills the body, slim side buttons) and `Bar` (minimal floating bar with the main buttons and no preview
  frame). Layout is driven by the same skin data, so a custom model with a screen works with any preset.
- **Themes:** every skin can have variants (for example a game-themed color set), picked on the component or
  by the game at runtime with `SetSkin(skin)`.
- **Defaults:** with no skin set, the kit uses the built-in `Default` skin (dark rounded panel from 7.1).
- **What stays fixed:** the button functions, the icons' meaning, the simple English default labels and the
  privacy rules (no forced logo, no data sent out). A skin can change how they look, not what the kit does.
- **Samples:** the package ships 3 sample skins (Default Dark, Light, HandCam) and one example custom model
  skin, so a developer can copy one and edit it in the editor.

### 7.3 Tablet behavior

- The player gets the tablet with the spawn button (default X) and can put it away with the small **Put away**
  button. It follows the hand or the world like a normal VR prop (set in the editor settings window).
- The tablet also has a key pad (paste URL and key) and a "Forget stream key" button, so stream setup is
  paste-once and no code.
- The tablet prefab uses Unity UI (uGUI) on a world-space canvas with a Plate/URP-compatible unlit shader, so
  it works with URP and Built-in render pipelines and is easy to re-skin.

## 8. Repo layout

```
README.md
LICENSE
docs/SPEC.md
unity/Packages/com.gobovr.viewfinder/     UPM package
  package.json
  Runtime/                                ViewfinderCamera, Encoder, ClipWriter, RecapBuffer, Stream, Tablet UI
  Runtime/UI/                             Tablet UI, layouts, ViewfinderSkin (theme and model swap)
  Skins~/                                 sample skins (Default Dark, Light, HandCam, custom model example)
  Runtime/Android/                        MediaCodec/MediaMuxer/MediaStore bridge
  Shaders/                                Blit/encode shader
  Samples~/QuestCameraTest/               sample scene
rust/viewfinder-rtmp/                     crate cdylib + C ABI
  src/lib.rs, src/rtmp/, src/flv/, src/stats.rs, src/audio.rs
  cargo config for arm64-linux-android
```

## 9. Testing plan

1. **Unity 6 test project (first):** on a Quest 3, render a texture, encode with MediaCodec, save a 10 s clip,
   take a photo. This is the main risk and comes before the nicer UI.
1b. **Zero-code check:** a developer can import the package, drag in the prefab, change options in the
   editor settings window, and press X in the headset to get the tablet. No code edits.
2. **Rust RTMP:** stream a test pattern to a local MediaMTX RTMP server, check it plays in ffplay/VLC. Then
   test Twitch/YouTube if keys are available.
3. **Audio:** mic clip and stream audio sync; then game audio mix.
4. **Tablet prefab and UI:** all buttons on the Quest 3; pasted stream URL and key remembered across restart.
4b. **Skins:** swap the skin, colors, icons and a custom model prefab in the editor window; all buttons work
   the same on the Quest 3.
5. **Recap:** 15/30/60 s, keyframe alignment, buffer still filling, memory bound.
6. **Limits:** 1080p heat warning, camera off stops the encoder, storage-full error, stream reconnect after
   network drop.

## 10. Open questions

- Capture source: mono copy of the main camera view (planned) or one eye of the stereo render?
- Clip save: `MediaMuxer` in C#/Java bridge (planned) or reuse the Rust muxer for MP4 too?
- Quest gallery visibility: check `MediaStore` `Movies/Viewfinder` and `Pictures/Viewfinder` show in the Quest
  gallery app on current Horizon OS.
- _rml_rtmp_ viability for arm64 Android; fallback is a small own client.
- Which libraries to use: FFmpeg (LGPL build, or only for test tools and audio helpers), `rml_rtmp`, or a
  small own RTMP client. Pick per part, keep notices, and keep the MIT core clean.
- 1080p on Quest 3: stable bitrate and thermal behavior in long sessions.
