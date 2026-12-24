# Viewfinder

![License: MIT](https://img.shields.io/badge/license-MIT-green)
![Unity](https://img.shields.io/badge/Unity-6000.3-000000?logo=unity&logoColor=white)
![Platform](https://img.shields.io/badge/platform-Meta%20Quest%20(Android%20arm64)-3DDC84?logo=android&logoColor=white)
![AI-assisted](https://img.shields.io/badge/AI--assisted-Codebuff-blue)
![Last commit](https://img.shields.io/github/last-commit/GoboVR/viewfinder)

> [!WARNING]
> **AI-assisted.** This project was written with an AI coding assistant and only lightly reviewed by a human. It renders a camera, encodes video and opens network connections (RTMP to a stream server that you choose). A bug can crash your Unity game, fill storage or send a stream to the wrong place, so read the code and test it in a project copy before you ship it.

An MIT-licensed, drop-in camera kit for Unity VR games, made for Meta Quest first and PC VR later.
Add one prefab and one component. Your players get a simple camera tablet with big buttons.

- **Photo:** hold the tablet and press the shutter. Saves a PNG to the Quest gallery.
- **Clips:** press record to start and stop. Saves a video clip to the gallery.
- **Recap:** a rolling buffer of the last 15, 30 or 60 seconds stays in RAM. Press **Save Recap** to write the last 30 seconds as a clip. Nothing touches storage until you save.
- **Live stream:** paste an RTMP URL and key once. Start and stop with a button. See kbps, dropped frames and time.
- One encoder pipeline serves live view, clips, stream and Recap. It uses the Quest hardware encoder (MediaCodec), not the CPU, and only runs while the camera is on.

**Privacy:** no tracking, no analytics, no account, no game key, no forced logo, no data sent out.
The only network connection is the RTMP server that the player enters.

**Libraries:** the kit can use other open-source libraries where they help, for example FFmpeg (for audio/video
helpers or test tools), `rml_rtmp`, or Unity packages. We prefer permissive licenses (MIT, BSD, Apache-2.0).
An LGPL library such as an LGPL build of FFmpeg is fine as an optional part if its license is kept. We keep
the license and notice of every library we use, and list it here.

The full design is in [docs/SPEC.md](docs/SPEC.md).

## Status

Design stage. The spec is written. Unity test project, Rust RTMP library and camera tablet prefab are next.

## Player controls

| Button | Icon | Label | What it does |
|---|---|---|---|
| Shutter | camera | **Photo** | Saves a PNG to the gallery |
| Record | dot | **Record** | Starts or stops a clip |
| Recap | rewind | **Save Recap** | Saves the last 15/30/60 s as a clip |
| Stream | antenna | **Stream** | Starts or stops the live stream |
| Settings | gear | **Settings** | Resolution, bitrate, recap length, stream URL and key |

Labels use simple English and plain icons so players can use the tablet without reading a manual.

## Look and feel

The tablet has the same simple feel as the liv-style VR camera panels: a dark, rounded floating panel with a
big live preview, a status pill (red dot and timer while recording, live dot while streaming), a row of big
round buttons with plain icons, and colors that change with the state (white idle, red recording, amber
Recap, blue-green live). Settings slides over the preview.

The look is our own original design. We do not copy LIV assets, code, icons, logo or name, and there is no
forced logo.

## Make it yours: skins

The look is a **skin** (a `ViewfinderSkin` asset). Your game can give the tablet its own model, colors,
icons, font and labels and keep the same buttons and functions, like a game with its own camera prop and
liv-style controls.

- In **Tools > Viewfinder > Settings**, pick a skin preset or press **New skin**.
- Change the panel model prefab (any mesh with a screen), accent colors per state, background, button size,
  layout preset (Tablet, HandCam, Bar), icons, font, labels, haptics and sounds. Change nothing in code.
- Three sample skins come with the package: Default Dark, Light and HandCam. Copy one and edit it.
- At runtime, call `cam.Skin = skin;` or `cam.SetSkin(skin);` to switch.
- A skin changes how the camera looks, not what it does: the button functions, default labels and privacy
  rules stay the same.

## For developers: no code needed

1. Import the package `com.gobovr.viewfinder` (or copy the folder into `Assets/`). Also accept the prompt to add the sample scene to your build.
2. Drag the `ViewfinderCamera` prefab into your scene and press Play. The kit finds your XR camera and origin by itself. You do not need to wire references.
3. Open **Tools > Viewfinder > Settings** (a normal Unity editor window) and set what you want: resolution, bitrate, Recap length, the spawn button, and whether the tablet follows the hand or the world. The settings are saved in the prefab and in the scene.

That is all. The player can now press the spawn button (default **X** on the left controller) to get the camera tablet.

### The spawn button

- Press **X** to spawn the camera tablet and bring it to the player's hand. Press **X** again while the tablet is out of reach to bring it back to you.
- In the settings window you can pick another button or hand: X, Y, A, B, menu, grip or trigger, on the left or right controller.
- The kit reads the button through the Unity Input System (or the XR input device in the legacy input manager). No action asset setup is needed.
- You can turn the spawn button off in the settings window if your game has its own button.

### Using the C# API (optional)

If your game wants to drive the camera from its own UI or a script:

```csharp
var cam = FindFirstObjectByType<ViewfinderCamera>();
cam.StartCamera();                      // 720p30, 4 Mbps, 30 s recap
cam.SavePhoto();                        // PNG to the gallery
cam.StartClip();  cam.StopClip();       // MP4 clip to the gallery
cam.SaveRecap();                        // last 30 s as a clip
cam.StartStream(url, key);              // RTMP live stream
cam.StopStream();
cam.ToggleTablet();                     // same as the spawn button
cam.SetResolution(1920, 1080);          // 1080p shows a heat warning
cam.SetBitrate(6_000_000);
cam.SetRecapSeconds(60);                // 15, 30 or 60
```

## Defaults and limits

| Setting | Default | Options |
|---|---|---|
| Resolution | 1280x720 | 1280x720, 1920x1080 (heat warning) |
| Frame rate | 30 fps | 30 fps in v1 |
| Video bitrate | 4 Mbps | 1 to 12 Mbps |
| Video codec | H.264 (AVC), hardware MediaCodec | - |
| Audio codec | AAC-LC, 44.1 kHz stereo, 128 kbps | - |
| Recap length | 30 s | 15 s, 30 s, 60 s |
| Encoder state | off until the camera is on | - |
| Spawn button | X on the left controller | X, Y, A, B, menu, grip, trigger; off |
| Skin | Default Dark | Any skin asset; presets Tablet, HandCam, Bar |

## Repo layout

```
docs/SPEC.md                       Design spec
unity/Packages/com.gobovr.viewfinder/   Unity package (runtime, shaders, sample scene)
rust/viewfinder-rtmp/              Rust native library: RTMP, FLV mux, stats (cdylib)
LICENSE                            MIT
```

## Building

- **Unity:** Unity 6000.3 (Unity 6), Android build target, arm64, IL2CPP. Do heavy builds on a build PC, not on a small server.
- **Rust:** `cargo build --release --target aarch64-linux-android` (Android) and `cargo build --release` (desktop later). The Android build needs the NDK linker; set the target linker in `.cargo/config.toml`.

## License

MIT. See [LICENSE](LICENSE).
