using System;
using System.IO;
using UnityEditor;
using UnityEditor.Android;
using UnityEditor.Build;
using UnityEditor.Build.Reporting;
using UnityEditor.SceneManagement;
using UnityEngine;
using UnityEngine.SceneManagement;

namespace VF.EditorTools
{
    // Viewfinder step 3 test project: creates the test scene and builds the Android APK.
    // Batchmode:
    //   Unity.exe -batchmode -projectPath C:\Users\Gobo\ViewfinderTest -executeMethod VF.EditorTools.VFBuildTools.BuildAndroid -logFile C:\Users\Gobo\tmp\vf-build.log
    public static class VFBuildTools
    {
        const string ScenePath = "Assets/Scenes/ViewfinderEncodeTest.unity";

        [MenuItem("Viewfinder Test/Configure and Build Android APK")]
        public static void BuildAndroid()
        {
            try
            {
                Configure();
                CreateScene();
                Directory.CreateDirectory("Builds");
                var options = new BuildPlayerOptions
                {
                    scenes = new[] { ScenePath },
                    locationPathName = "Builds/ViewfinderTest.apk",
                    target = BuildTarget.Android,
                    options = BuildOptions.None
                };
                Debug.Log("[VF] Build Android start -> " + options.locationPathName);
                BuildReport report = BuildPipeline.BuildPlayer(options);
                Debug.Log("[VF] BUILD RESULT " + report.summary.result + " errors=" + report.summary.totalErrors + " warnings=" + report.summary.totalWarnings + " size=" + report.summary.totalSize + " time=" + report.summary.totalTime);
                if (Application.isBatchMode) EditorApplication.Exit(report.summary.result == BuildResult.Succeeded ? 0 : 1);
            }
            catch (Exception e)
            {
                Debug.Log("[VF] BUILD EXCEPTION " + e);
                if (Application.isBatchMode) EditorApplication.Exit(1);
                throw;
            }
        }

        static void Configure()
        {
            PlayerSettings.companyName = "GoboVR";
            PlayerSettings.productName = "ViewfinderTest";
            PlayerSettings.SetApplicationIdentifier(NamedBuildTarget.Android, "com.gobovr.viewfindertest");
            PlayerSettings.bundleVersion = "0.1.0";
            PlayerSettings.Android.bundleVersionCode = 1;
            // min/target SDK 32 are set in ProjectSettings.asset (AndroidMinSdkVersion / AndroidTargetSdkVersion).
            PlayerSettings.SetScriptingBackend(NamedBuildTarget.Android, ScriptingImplementation.IL2CPP);
            PlayerSettings.Android.targetArchitectures = AndroidArchitecture.ARM64;
            PlayerSettings.Android.forceInternetPermission = false;
            PlayerSettings.Android.forceSDCardPermission = false;
            AssetDatabase.SaveAssets();
            Debug.Log("[VF] Configured: IL2CPP ARM64, API 32, com.gobovr.viewfindertest");
        }

        static Material MakeMat(string name, Color c)
        {
            Directory.CreateDirectory("Assets/Test");
            string path = "Assets/Test/" + name + ".mat";
            var mat = AssetDatabase.LoadAssetAtPath<Material>(path);
            if (mat == null)
            {
                Shader shader = Shader.Find("Unlit/Color");
                if (shader == null) shader = Shader.Find("Standard");
                mat = new Material(shader);
                AssetDatabase.CreateAsset(mat, path);
            }
            mat.color = c;
            EditorUtility.SetDirty(mat);
            return mat;
        }

        static GameObject MakeCube(string name, Vector3 pos, Vector3 scale, Material mat, Vector3 rotAxis, float speed, Vector3 moveAxis, float moveRange)
        {
            var go = GameObject.CreatePrimitive(PrimitiveType.Cube);
            go.name = name;
            go.transform.position = pos;
            go.transform.localScale = scale;
            go.GetComponent<Renderer>().sharedMaterial = mat;
            var r = go.AddComponent<VFRotator>();
            r.axis = rotAxis;
            r.degreesPerSecond = speed;
            r.moveAxis = moveAxis;
            r.moveRange = moveRange;
            return go;
        }

        [MenuItem("Viewfinder Test/Create Test Scene")]
        public static void CreateScene()
        {
            Directory.CreateDirectory("Assets/Scenes");
            Scene scene = EditorSceneManager.NewScene(NewSceneSetup.EmptyScene, NewSceneMode.Single);

            // Capture camera: fixed pose, 16:9 view of the colored cubes.
            var camGo = new GameObject("CaptureCamera");
            camGo.tag = "MainCamera";
            camGo.transform.position = new Vector3(0f, 1.6f, -3.2f);
            camGo.transform.rotation = Quaternion.Euler(0f, 0f, 0f);
            var cam = camGo.AddComponent<Camera>();
            cam.clearFlags = CameraClearFlags.SolidColor;
            cam.backgroundColor = new Color(0.04f, 0.07f, 0.18f, 1f);
            cam.fieldOfView = 55f;
            cam.nearClipPlane = 0.05f;
            cam.farClipPlane = 50f;
            cam.enabled = true;
            camGo.AddComponent<AudioListener>();

            var lightGo = new GameObject("Light");
            var light = lightGo.AddComponent<Light>();
            light.type = LightType.Directional;
            lightGo.transform.rotation = Quaternion.Euler(45f, -30f, 0f);

            Material red = MakeMat("mat_red", new Color(0.95f, 0.15f, 0.15f));
            Material green = MakeMat("mat_green", new Color(0.15f, 0.9f, 0.25f));
            Material blue = MakeMat("mat_blue", new Color(0.2f, 0.4f, 1f));
            Material white = MakeMat("mat_white", new Color(1f, 0.85f, 0.1f));

            MakeCube("CubeRed", new Vector3(-1.2f, 1.5f, 0f), new Vector3(0.8f, 0.8f, 0.8f), red, Vector3.up, 90f, Vector3.up, 0.3f);
            MakeCube("CubeGreen", new Vector3(0f, 1.5f, 0.4f), new Vector3(0.9f, 0.9f, 0.9f), green, Vector3.right, 70f, Vector3.up, 0.4f);
            MakeCube("CubeBlue", new Vector3(1.2f, 1.5f, 0f), new Vector3(0.8f, 0.8f, 0.8f), blue, Vector3.forward, 110f, Vector3.up, 0.3f);
            MakeCube("CubeBar", new Vector3(0f, 0.7f, 0f), new Vector3(3.2f, 0.12f, 0.12f), white, Vector3.forward, 45f, Vector3.right, 0.8f);

            var testGo = new GameObject("EncodeTest");
            var test = testGo.AddComponent<VFEncodeTest>();
            test.captureCamera = cam;

            EditorSceneManager.SaveScene(scene, ScenePath);
            EditorBuildSettings.scenes = new[] { new EditorBuildSettingsScene(ScenePath, true) };
            AssetDatabase.SaveAssets();
            Debug.Log("[VF] Scene saved: " + ScenePath);
        }
    }
}
