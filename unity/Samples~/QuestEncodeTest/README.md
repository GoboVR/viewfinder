# Quest encode test (step 3 proof)

A minimal Unity 6000.3.25f1 Android project used to prove the camera kit core on Meta Quest 3
before building the real prefab. It renders a 1280x720 texture with moving colored cubes, encodes
10 seconds with the Android MediaCodec hardware H.264 encoder (ByteBuffer NV12 input), writes the
clip with MediaMuxer to `Movies/Viewfinder` in the gallery, and saves a PNG photo to
`Pictures/Viewfinder`.

It is not the Viewfinder package. It is the test that came first.

## How to run

Batchmode build (Android, IL2CPP, ARM64, API 32):

```
Unity.exe -batchmode -quit -projectPath C:\Users\Gobo\ViewfinderTest ^
  -executeMethod VF.EditorTools.VFBuildTools.BuildAndroid ^
  -logFile C:\Users\Gobo\tmp\vf-build.log
```

The APK is written to `Builds/ViewfinderTest.apk`. Install it on the Quest with
`adb install -r -g ViewfinderTest.apk`, start it, then check:

```
adb logcat -s Unity | grep VFTEST
adb shell run-as com.gobovr.viewfindertest cat files/result.txt
adb pull /sdcard/Android/data/com.gobovr.viewfindertest/files/clip10s.mp4
adb pull /sdcard/Android/data/com.gobovr.viewfindertest/files/photo.png
adb shell ls /sdcard/Movies/Viewfinder /sdcard/Pictures/Viewfinder
```

`result.txt` has `result=OK` when the clip has over 100 packets and at least 5 keyframes.
