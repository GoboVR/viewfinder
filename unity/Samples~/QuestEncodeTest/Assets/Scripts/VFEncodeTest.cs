using System;
using System.Collections;
using System.Diagnostics;
using System.IO;
using System.Text;
using UnityEngine;
using Debug = UnityEngine.Debug;

// Viewfinder step 3 proof: render a 720p texture, encode it with Android MediaCodec (H.264),
// write a 10 s MP4 with MediaMuxer into the gallery, and save a PNG photo into the gallery.
// Writes a summary to Application.persistentDataPath/result.txt and logcat (tag VFTEST).
public class VFEncodeTest : MonoBehaviour
{
    public Camera captureCamera;
    public int width = 1280;
    public int height = 720;
    public float clipSeconds = 10f;
    public int bitrate = 4000000;
    public int fps = 30;

    const string Tag = "VFTEST";
    string status = "starting";
    Exception error;

    AndroidJavaObject codec, muxer, info;
    AndroidJavaObject resolver, videoCollection, imageCollection;
    int trackIndex = -1;
    bool muxerStarted = false;
    int packets = 0, keyFrames = 0, configPackets = 0;
    long maxPts = 0;
    string codecName = "?";
    RenderTexture rt;
    Texture2D tex;
    byte[] nv12, mp4Bytes;
    string tmpPath, clipPath, photoPath;
    bool photoOk = false, clipOk = false, galleryClip = false, galleryPhoto = false;
    int photoFrame = 100;

    void OnGUI()
    {
        GUI.Label(new Rect(20, 20, 1200, 60), "Viewfinder test: " + status);
    }

    IEnumerator Start()
    {
        Application.targetFrameRate = 60;
        yield return new WaitForSeconds(1.0f);
        status = "setup";
        try { Setup(); } catch (Exception e) { error = e; Log("SETUP EXCEPTION " + e); }

        if (error == null)
        {
            status = "encoding";
            yield return StartCoroutine(EncodeLoop());
            status = "finishing clip";
            try { Finish(); } catch (Exception e) { error = e; Log("FINISH EXCEPTION " + e); }
        }
        Report();
    }

    void Log(string m)
    {
        Debug.Log(Tag + " " + m);
    }

    void Setup()
    {
        string dir = Application.persistentDataPath;
        tmpPath = Path.Combine(dir, "vf_clip_tmp.mp4");
        clipPath = Path.Combine(dir, "clip10s.mp4");
        photoPath = Path.Combine(dir, "photo.png");
        if (File.Exists(tmpPath)) File.Delete(tmpPath);

        // Android context for MediaStore.
        var up = new AndroidJavaClass("com.unity3d.player.UnityPlayer");
        var activity = up.GetStatic<AndroidJavaObject>("currentActivity");
        resolver = activity.Call<AndroidJavaObject>("getContentResolver");
        videoCollection = new AndroidJavaClass("android.provider.MediaStore$Video$Media").GetStatic<AndroidJavaObject>("EXTERNAL_CONTENT_URI");
        imageCollection = new AndroidJavaClass("android.provider.MediaStore$Image$Media").GetStatic<AndroidJavaObject>("EXTERNAL_CONTENT_URI");

        // Capture texture.
        rt = new RenderTexture(width, height, 24, RenderTextureFormat.ARGB32);
        rt.Create();
        tex = new Texture2D(width, height, TextureFormat.RGBA32, false);
        captureCamera.targetTexture = rt;
        captureCamera.enabled = true;
        nv12 = new byte[width * height * 3 / 2];

        // Configure hardware H.264 encoder with ByteBuffer input (NV12).
        var format = new AndroidJavaClass("android.media.MediaFormat").CallStatic<AndroidJavaObject>("createVideoFormat", "video/avc", width, height);
        format.Call<AndroidJavaObject>("setInteger", "bitrate", bitrate);
        format.Call<AndroidJavaObject>("setInteger", "frame-rate", fps);
        format.Call<AndroidJavaObject>("setInteger", "i-frame-interval", 1);
        format.Call<AndroidJavaObject>("setInteger", "color-format", 21); // COLOR_FormatYUV420SemiPlanar
        var codecClass = new AndroidJavaClass("android.media.MediaCodec");
        codec = codecClass.CallStatic<AndroidJavaObject>("createEncoderByType", "video/avc");
        codec.Call<AndroidJavaObject>("configure", format, (AndroidJavaObject)null, (AndroidJavaObject)null, 1);
        codec.Call("start");
        codecName = codec.Call<string>("getName");
        Log("encoder started: " + codecName);
        info = new AndroidJavaObject("android.media.MediaCodec$BufferInfo");
        muxer = new AndroidJavaObject("android.media.MediaMuxer", tmpPath, 0);
    }

    IEnumerator EncodeLoop()
    {
        yield return new WaitForSeconds(0.5f);

        int frames = Mathf.RoundToInt(clipSeconds * fps);
        photoFrame = frames / 3;
        var sw = Stopwatch.StartNew();
        long ptsUs;

        for (int f = 0; f < frames; f++)
        {
            yield return new WaitForEndOfFrame();

            // Read the render texture.
            var prev = RenderTexture.active;
            RenderTexture.active = rt;
            tex.ReadPixels(new Rect(0, 0, width, height), 0, 0, false);
            tex.Apply(false);
            RenderTexture.active = prev;

            if (f == photoFrame)
            {
                SavePhoto();
            }

            // RGBA -> NV12 (BT.601 limited range).
            RGBAtoNV12(tex.GetRawTextureData<Color32>(), nv12, width, height);

            ptsUs = (long)f * 1000000L / fps;

            // Feed input buffer (wait up to 100 ms).
            int inIdx = codec.Call<int>("dequeueInputBuffer", 100000L);
            if (inIdx >= 0)
            {
                var ibuf = codec.Call<AndroidJavaObject>("getInputBuffer", inIdx);
                ibuf.Call("put", nv12, 0, nv12.Length);
                codec.Call("queueInputBuffer", inIdx, 0, nv12.Length, ptsUs, 0);
            }
            else
            {
                Log("frame " + f + ": no input buffer (" + inIdx + ")");
            }

            Drain(0);

            // Pace to 30 fps real time.
            double targetMs = (f + 1) * 1000.0 / fps;
            while (sw.Elapsed.TotalMilliseconds < targetMs)
            {
                Drain(0);
                yield return null;
            }
        }

        // End of stream.
        long lastPts = (long)frames * 1000000L / fps;
        int eosIdx = codec.Call<int>("dequeueInputBuffer", 500000L);
        if (eosIdx >= 0)
        {
            codec.Call("queueInputBuffer", eosIdx, 0, 0, lastPts, 4); // BUFFER_FLAG_END_OF_STREAM
        }
        Drain(1);
        Log("loop done: frames=" + frames + " packets=" + packets + " keyFrames=" + keyFrames + " config=" + configPackets + " maxPts=" + maxPts);
    }

    void Finish()
    {
        try { codec.Call("stop"); } catch (Exception e) { Log("codec stop: " + e.Message); }
        try { codec.Call("release"); } catch (Exception e) { Log("codec release: " + e.Message); }
        codec = null;
        if (muxerStarted)
        {
            try { muxer.Call("stop"); } catch (Exception e) { Log("muxer stop: " + e.Message); }
            try { muxer.Call("release"); } catch (Exception e) { Log("muxer release: " + e.Message); }
            muxerStarted = false;
        }

        if (File.Exists(tmpPath))
        {
            mp4Bytes = File.ReadAllBytes(tmpPath);
            File.WriteAllBytes(clipPath, mp4Bytes);
            clipOk = mp4Bytes.Length > 10000;
            galleryClip = SaveToGallery(mp4Bytes, "Viewfinder_10s.mp4", "video/mp4", "Movies/Viewfinder");
            Log("clip saved bytes=" + mp4Bytes.Length + " gallery=" + galleryClip);
        }
        else
        {
            Log("clip temp file missing");
        }
    }

    void Report()
    {
        bool ok = error == null && clipOk && keyFrames >= 5 && packets > 100;
        status = ok ? "DONE OK" : "DONE FAIL";
        var sb = new StringBuilder();
        sb.AppendLine("result=" + (ok ? "OK" : "FAIL"));
        sb.AppendLine("photoOk=" + photoOk + " photoBytes=" + (File.Exists(photoPath) ? new FileInfo(photoPath).Length : 0));
        sb.AppendLine("clipOk=" + clipOk + " clipBytes=" + (File.Exists(clipPath) ? new FileInfo(clipPath).Length : 0));
        sb.AppendLine("galleryClip=" + galleryClip + " galleryPhoto=" + galleryPhoto);
        sb.AppendLine("codec=" + codecName);
        sb.AppendLine("muxerPackets=" + packets + " keyFrames=" + keyFrames + " configPackets=" + configPackets + " maxPtsUs=" + maxPts);
        if (error != null) sb.AppendLine("error=" + error.GetType().Name + ": " + error.Message);
        sb.AppendLine("persistentDataPath=" + Application.persistentDataPath);
        try { File.WriteAllText(Path.Combine(Application.persistentDataPath, "result.txt"), sb.ToString()); } catch (Exception e) { Log("result file: " + e.Message); }
        Log("RESULT " + (ok ? "OK" : "FAIL") + " | " + sb.ToString().Replace("\r", "").Replace("\n", " ; "));
    }

    void Drain(int waitUs)
    {
        while (codec != null)
        {
            int outIdx = codec.Call<int>("dequeueOutputBuffer", info, (long)waitUs);
            if (outIdx == -1) break;
            if (outIdx == -3) // INFO_OUTPUT_FORMAT_CHANGED
            {
                var of = codec.Call<AndroidJavaObject>("getOutputFormat");
                if (!muxerStarted)
                {
                    trackIndex = muxer.Call<int>("addTrack", of);
                    muxer.Call("start");
                    muxerStarted = true;
                    Log("output format: " + of.Call<string>("toString") + " track=" + trackIndex);
                }
                continue;
            }
            if (outIdx == -2) continue; // INFO_OUTPUT_BUFFERS_CHANGED
            if (outIdx < 0) break;

            int flags = info.Get<int>("flags");
            int size = info.Get<int>("size");
            long p = info.Get<long>("presentationTimeUs");
            if (size > 0) WritePacket(outIdx, flags, size, p);
            codec.Call("releaseOutputBuffer", outIdx, false);
            if ((flags & 4) != 0) break; // EOS
            if (waitUs == 0) break;
        }
    }

    void WritePacket(int outIdx, int flags, int size, long ptsUs)
    {
        if ((flags & 2) != 0) // codec config (SPS/PPS): goes into muxer format, not a sample
        {
            configPackets++;
            return;
        }
        var obuf = codec.Call<AndroidJavaObject>("getOutputBuffer", outIdx);
        byte[] data = new byte[size];
        obuf.Call("position", 0);
        obuf.Call<AndroidJavaObject>("get", data, 0, size);
        if (!muxerStarted)
        {
            Log("packet before muxer start (flags=" + flags + " size=" + size + ")");
            return;
        }
        var wrapped = new AndroidJavaClass("java.nio.ByteBuffer").CallStatic<AndroidJavaObject>("wrap", data);
        info.Set<int>("flags", flags);
        info.Set<int>("offset", 0);
        info.Set<int>("size", size);
        info.Set<long>("presentationTimeUs", ptsUs);
        muxer.Call("writeSampleData", trackIndex, wrapped, info);
        packets++;
        if ((flags & 1) != 0) keyFrames++;
        if (ptsUs > maxPts) maxPts = ptsUs;
        if (packets <= 3) Log("packet " + packets + " flags=" + flags + " size=" + size + " pts=" + ptsUs);
    }

    void SavePhoto()
    {
        try
        {
            byte[] png = tex.EncodeToPNG();
            File.WriteAllBytes(photoPath, png);
            photoOk = png != null && png.Length > 1000;
            galleryPhoto = SaveToGallery(png, "Viewfinder_photo.png", "image/png", "Pictures/Viewfinder");
            Log("photo saved bytes=" + (png == null ? 0 : png.Length) + " gallery=" + galleryPhoto);
        }
        catch (Exception e)
        {
            Log("photo EXCEPTION " + e);
        }
    }

    bool SaveToGallery(byte[] data, string displayName, string mime, string relativePath)
    {
        try
        {
            bool isVideo = mime.StartsWith("video");
            var cv = new AndroidJavaObject("android.content.ContentValues");
            cv.Call("put", "_display_name", displayName);
            cv.Call("put", "mime_type", mime);
            cv.Call("put", "relative_path", relativePath);
            cv.Call("put", "is_pending", 1);
            var uri = resolver.Call<AndroidJavaObject>("insert", isVideo ? videoCollection : imageCollection, cv);
            if (uri == null)
            {
                Log("gallery insert returned null for " + displayName);
                return false;
            }
            var os = resolver.Call<AndroidJavaObject>("openOutputStream", uri, "w");
            os.Call("write", data);
            os.Call("flush");
            os.Call("close");
            var cv2 = new AndroidJavaObject("android.content.ContentValues");
            cv2.Call("put", "is_pending", 0);
            resolver.Call<int>("update", uri, cv2, (string)null, (string[])null);
            Log("gallery saved " + displayName + " -> " + uri.Call<string>("toString"));
            return true;
        }
        catch (Exception e)
        {
            Log("gallery EXCEPTION " + displayName + ": " + e);
            return false;
        }
    }

    static void RGBAtoNV12(Unity.Collections.NativeArray<Color32> px, byte[] nv12, int w, int h)
    {
        int ySize = w * h;
        for (int row = 0; row < h; row++)
        {
            int rBase = row * w;
            bool evenRow = (row & 1) == 0;
            for (int col = 0; col < w; col++)
            {
                Color32 c = px[rBase + col];
                int y = ((66 * c.r + 129 * c.g + 25 * c.b + 128) >> 8) + 16;
                if (y < 0) y = 0; else if (y > 255) y = 255;
                nv12[rBase + col] = (byte)y;
                if (evenRow && (col & 1) == 0)
                {
                    int u = ((-38 * c.r - 74 * c.g + 112 * c.b + 128) >> 8) + 128;
                    int v = ((112 * c.r - 94 * c.g - 18 * c.b + 128) >> 8) + 128;
                    if (u < 0) u = 0; else if (u > 255) u = 255;
                    if (v < 0) v = 0; else if (v > 255) v = 255;
                    int uvIndex = ySize + (row >> 1) * w + col;
                    nv12[uvIndex] = (byte)u;
                    nv12[uvIndex + 1] = (byte)v;
                }
            }
        }
    }
}
