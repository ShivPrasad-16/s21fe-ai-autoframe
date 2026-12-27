# S21 FE AI Auto-Frame (Rust + Android CameraX)

Real-time, zero-allocation **AI Auto-Framing (Virtual PTZ)** camera application built in **Rust** for the **Samsung Galaxy S21 FE** (`arm64-v8a`), with an Android Kotlin + CameraX frontend.

## Architecture

```text
CameraX (YUV_420_888 @ 720p)
       │  Zero-copy Direct ByteBuffer (JNI)
       ▼
Rust Engine (libautoframe_core.so — aarch64-linux-android)
  ├── SubjectDetector: YCbCr skin-chroma + luma-contrast + temporal motion + integral image + NMS
  └── AutoFramer: Virtual PTZ controller (Solo / Group / Presenter, headroom, deadzone, adaptive smoothing)
       │  Smoothed [cropX, cropY, cropW, cropH, zoom, detections]
       ▼
Android PreviewView + AutoFrameOverlayView (Real-time Virtual Pan/Tilt/Zoom + HUD)
```

## Features

- **Pure-Rust AI/CV Core (`rust/`)**: Zero external crate dependencies, zero per-frame heap allocations, direct `YUV_420_888` plane sampling with sensor rotation handling (`0°/90°/180°/270°`).
- **3 Framing Modes**:
  - **Solo**: Locks onto the primary subject with rule-of-thirds headroom.
  - **Group**: Dynamically widens to frame multiple people together.
  - **Presenter**: Biases toward active motion for demos and talks.
- **Cinematic Virtual Gimbal**: Hysteresis deadzone prevents micro-jitter; adaptive exponential damping smoothly pans/zooms up to `2.5x` and holds framing briefly if a subject turns away.
- **Samsung Galaxy S21 FE Optimized**: Targets `arm64-v8a` (`minSdk 26`, `targetSdk 34`), supports both the 32MP front selfie camera and 12MP rear wide camera.

## Project Structure

- `rust/` — Pure-Rust `autoframe_core` library (`cdylib` + `rlib`) + unit tests + raw JNI FFI bridge.
- `android/` — Kotlin + CameraX + Material 3 Android application (`com.s21fe.autoframe`).
- `scripts/build_rust_android.ps1` — PowerShell script to cross-compile `libautoframe_core.so` with Android NDK and copy it into `jniLibs/arm64-v8a/`.
- `.github/workflows/android-rust-ci.yml` — Automated Rust unit tests and ARM64 cross-compilation CI.

## Download & Install on Samsung S21 FE (APK)

1. Open the **[Releases page](https://github.com/ShivPrasad-16/s21fe-ai-autoframe/releases)** on your Samsung Galaxy S21 FE.
2. Download **`AI-Based-Auto-Framing.apk`** from the latest release.
3. Tap the downloaded `.apk` file (enable *Install unknown apps* for your browser/Files app if prompted) and grant **Camera** permission when opening **AI Based Auto Framing**.

## Quick Start (Build from Source)

### 1. Run Rust Unit Tests
```powershell
cd rust
cargo test
```

### 2. Cross-Compile Rust Core for Samsung S21 FE (`arm64-v8a`)
```powershell
.\scripts\build_rust_android.ps1
```

### 3. Build & Install on Your Samsung Galaxy S21 FE
1. Enable **USB Debugging** on your S21 FE (*Settings → Developer options*).
2. Open `android/` in **Android Studio** (or run Gradle) and click **Run** to install onto your connected S21 FE.
