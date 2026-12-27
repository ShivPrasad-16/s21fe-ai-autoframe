//! Zero-dependency JNI bridge for Android (`com.s21fe.autoframe.NativeAutoFramer`).
//!
//! Uses `GetDirectBufferAddress` for zero-copy access to CameraX `ImageProxy` Y/U/V
//! `ByteBuffer` planes and writes the resulting crop + detections into a pre-allocated
//! Kotlin `FloatArray`.

#![allow(non_snake_case, non_camel_case_types)]

use std::ffi::c_void;
use std::slice;

use crate::types::{CropTightness, Detection, FramingConfig, FramingMode, Rect, TrackingSpeed};
use crate::AutoFrameEngine;

pub type jint = i32;
pub type jlong = i64;
pub type jfloat = f32;
pub type jsize = i32;
pub type jobject = *mut c_void;
pub type jfloatArray = *mut c_void;

/// Minimal JNIEnv vtable layout (exact indices verified against Android NDK `jni.h`).
#[repr(C)]
pub struct JNINativeInterface {
    _reserved0: *mut c_void,
    _reserved1: *mut c_void,
    _reserved2: *mut c_void,
    _reserved3: *mut c_void,
    _pad1: [*mut c_void; 167], // indices 4..170
    GetArrayLength: Option<unsafe extern "C" fn(env: *mut JNIEnv, array: jfloatArray) -> jsize>, // 171
    _pad2a: [*mut c_void; 33], // indices 172..204
    GetFloatArrayRegion: Option<
        unsafe extern "C" fn(
            env: *mut JNIEnv,
            array: jfloatArray,
            start: jsize,
            len: jsize,
            buf: *mut jfloat,
        ),
    >, // 205
    _pad2b: [*mut c_void; 7], // indices 206..212
    SetFloatArrayRegion: Option<
        unsafe extern "C" fn(
            env: *mut JNIEnv,
            array: jfloatArray,
            start: jsize,
            len: jsize,
            buf: *const jfloat,
        ),
    >, // 213
    _pad3: [*mut c_void; 16], // indices 214..229
    GetDirectBufferAddress:
        Option<unsafe extern "C" fn(env: *mut JNIEnv, buf: jobject) -> *mut c_void>, // 230
    GetDirectBufferCapacity: Option<unsafe extern "C" fn(env: *mut JNIEnv, buf: jobject) -> jlong>, // 231
}

const _: () = {
    let ptr_sz = std::mem::size_of::<*mut c_void>();
    assert!(std::mem::offset_of!(JNINativeInterface, GetArrayLength) == 171 * ptr_sz);
    assert!(std::mem::offset_of!(JNINativeInterface, GetFloatArrayRegion) == 205 * ptr_sz);
    assert!(std::mem::offset_of!(JNINativeInterface, SetFloatArrayRegion) == 213 * ptr_sz);
    assert!(std::mem::offset_of!(JNINativeInterface, GetDirectBufferAddress) == 230 * ptr_sz);
    assert!(std::mem::offset_of!(JNINativeInterface, GetDirectBufferCapacity) == 231 * ptr_sz);
};

pub type JNIEnv = *const JNINativeInterface;

#[no_mangle]
pub extern "C" fn Java_com_s21fe_autoframe_NativeAutoFramer_nativeCreate(
    _env: *mut JNIEnv,
    _class: jobject,
    mode: jint,
    smoothing: jfloat,
    max_zoom: jfloat,
) -> jlong {
    let config = FramingConfig {
        mode: FramingMode::from_i32(mode),
        smoothing: smoothing.clamp(0.05, 0.95),
        max_zoom: max_zoom.clamp(1.0, 4.0),
        ..FramingConfig::default()
    };
    let engine = Box::new(AutoFrameEngine::new(config));
    Box::into_raw(engine) as jlong
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_s21fe_autoframe_NativeAutoFramer_nativeDestroy(
    _env: *mut JNIEnv,
    _class: jobject,
    handle: jlong,
) {
    if handle != 0 {
        drop(Box::from_raw(handle as *mut AutoFrameEngine));
    }
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_s21fe_autoframe_NativeAutoFramer_nativeSetConfig(
    _env: *mut JNIEnv,
    _class: jobject,
    handle: jlong,
    mode: jint,
    smoothing: jfloat,
    max_zoom: jfloat,
) {
    if handle == 0 {
        return;
    }
    let engine = &mut *(handle as *mut AutoFrameEngine);
    let mut cfg = engine.config();
    cfg.mode = FramingMode::from_i32(mode);
    cfg.smoothing = smoothing.clamp(0.05, 0.95);
    cfg.max_zoom = max_zoom.clamp(1.0, 4.0);
    engine.set_config(cfg);
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_s21fe_autoframe_NativeAutoFramer_nativeReset(
    _env: *mut JNIEnv,
    _class: jobject,
    handle: jlong,
) {
    if handle != 0 {
        let engine = &mut *(handle as *mut AutoFrameEngine);
        engine.reset();
    }
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_s21fe_autoframe_NativeAutoFramer_nativeLockTarget(
    _env: *mut JNIEnv,
    _class: jobject,
    handle: jlong,
    norm_x: jfloat,
    norm_y: jfloat,
) {
    if handle != 0 {
        let engine = &mut *(handle as *mut AutoFrameEngine);
        engine.lock_target_at(norm_x, norm_y);
    }
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_s21fe_autoframe_NativeAutoFramer_nativeSetFramingOptions(
    _env: *mut JNIEnv,
    _class: jobject,
    handle: jlong,
    mode: jint,
    tightness: jint,
    speed: jint,
    max_zoom: jfloat,
) {
    if handle == 0 {
        return;
    }
    let engine = &mut *(handle as *mut AutoFrameEngine);
    let mut cfg = engine.config();
    cfg.mode = FramingMode::from_i32(mode);
    cfg.tightness = CropTightness::from_i32(tightness);
    cfg.speed = TrackingSpeed::from_i32(speed);
    cfg.max_zoom = max_zoom.clamp(1.0, 4.0);
    engine.set_config(cfg);
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_s21fe_autoframe_NativeAutoFramer_nativeSelectPerson(
    _env: *mut JNIEnv,
    _class: jobject,
    handle: jlong,
    norm_x: jfloat,
    norm_y: jfloat,
) {
    if handle != 0 {
        let engine = &mut *(handle as *mut AutoFrameEngine);
        engine.select_person_anchor(norm_x, norm_y);
    }
}

/// Feeds external neural AI detections (e.g. ML Kit Face Detection) into the Rust ePTZ engine.
/// `dets_array` holds `det_count` tuples of `[x, y, w, h, conf]` in normalized `[0, 1]` upright coords.
#[no_mangle]
pub unsafe extern "C" fn Java_com_s21fe_autoframe_NativeAutoFramer_nativeUpdateDetections(
    env: *mut JNIEnv,
    _class: jobject,
    handle: jlong,
    dets_array: jfloatArray,
    det_count: jint,
    out_array: jfloatArray,
) -> jint {
    if handle == 0 || env.is_null() || out_array.is_null() {
        return -1;
    }

    let vtable = &*(*env);
    let (Some(get_len), Some(get_floats), Some(set_floats)) = (
        vtable.GetArrayLength,
        vtable.GetFloatArrayRegion,
        vtable.SetFloatArrayRegion,
    ) else {
        return -2;
    };

    let count = det_count.clamp(0, 5) as usize;
    let mut dets = Vec::with_capacity(count);
    if count > 0 && !dets_array.is_null() {
        let in_len = get_len(env, dets_array).max(0) as usize;
        let needed = count * 5;
        if in_len >= needed {
            let mut raw = [0.0f32; 25];
            get_floats(env, dets_array, 0, needed as jsize, raw.as_mut_ptr());
            for i in 0..count {
                let b = i * 5;
                dets.push(Detection {
                    bbox: Rect::new(raw[b], raw[b + 1], raw[b + 2], raw[b + 3]).clamp_unit(),
                    confidence: raw[b + 4].clamp(0.0, 1.0),
                    motion_score: 0.0,
                });
            }
        }
    }

    let engine = &mut *(handle as *mut AutoFrameEngine);
    let state = engine.update_with_detections(dets);

    let mut packed = [0.0f32; 33];
    packed[0] = state.crop.x;
    packed[1] = state.crop.y;
    packed[2] = state.crop.width;
    packed[3] = state.crop.height;
    packed[4] = state.zoom;
    packed[5] = if state.tracking_locked { 1.0 } else { 0.0 };
    packed[6] = state.process_time_us as f32 / 1000.0;
    let out_det_count = state.detections.len().min(5);
    packed[7] = out_det_count as f32;

    for (i, det) in state.detections.iter().take(5).enumerate() {
        let base = 8 + i * 5;
        packed[base] = det.bbox.x;
        packed[base + 1] = det.bbox.y;
        packed[base + 2] = det.bbox.width;
        packed[base + 3] = det.bbox.height;
        packed[base + 4] = det.confidence;
    }

    let out_len = get_len(env, out_array).max(0) as usize;
    let write_len = out_len.min(packed.len()) as jsize;
    if write_len > 0 {
        set_floats(env, out_array, 0, write_len, packed.as_ptr());
    }

    0
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_s21fe_autoframe_NativeAutoFramer_nativeRefreshGridsYuv420(
    env: *mut JNIEnv,
    _class: jobject,
    handle: jlong,
    width: jint,
    height: jint,
    y_buf: jobject,
    y_row_stride: jint,
    u_buf: jobject,
    v_buf: jobject,
    uv_row_stride: jint,
    uv_pixel_stride: jint,
    rotation_deg: jint,
) -> jint {
    if handle == 0 || env.is_null() || y_buf.is_null() || u_buf.is_null() || v_buf.is_null() {
        return -1;
    }

    let vtable = &*(*env);
    let (Some(get_addr), Some(get_cap)) =
        (vtable.GetDirectBufferAddress, vtable.GetDirectBufferCapacity)
    else {
        return -2;
    };

    let y_ptr = get_addr(env, y_buf) as *const u8;
    let u_ptr = get_addr(env, u_buf) as *const u8;
    let v_ptr = get_addr(env, v_buf) as *const u8;
    if y_ptr.is_null() || u_ptr.is_null() || v_ptr.is_null() {
        return -3;
    }

    let y_slice = slice::from_raw_parts(y_ptr, get_cap(env, y_buf).max(0) as usize);
    let u_slice = slice::from_raw_parts(u_ptr, get_cap(env, u_buf).max(0) as usize);
    let v_slice = slice::from_raw_parts(v_ptr, get_cap(env, v_buf).max(0) as usize);

    let engine = &mut *(handle as *mut AutoFrameEngine);
    engine.refresh_grids_yuv420(
        width.max(0) as usize,
        height.max(0) as usize,
        y_slice,
        y_row_stride.max(1) as usize,
        u_slice,
        v_slice,
        uv_row_stride.max(1) as usize,
        uv_pixel_stride.max(1) as usize,
        rotation_deg,
    );
    0
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_s21fe_autoframe_NativeAutoFramer_nativeClearTarget(
    _env: *mut JNIEnv,
    _class: jobject,
    handle: jlong,
) {
    if handle != 0 {
        let engine = &mut *(handle as *mut AutoFrameEngine);
        engine.clear_target_lock();
    }
}

/// Processes a `YUV_420_888` frame and writes into `out_array`:
/// `[cropX, cropY, cropW, cropH, zoom, trackingLocked (0/1), procTimeMs, detCount, (x, y, w, h, conf)...]`
#[no_mangle]
pub unsafe extern "C" fn Java_com_s21fe_autoframe_NativeAutoFramer_nativeProcessYuv420(
    env: *mut JNIEnv,
    _class: jobject,
    handle: jlong,
    width: jint,
    height: jint,
    y_buf: jobject,
    y_row_stride: jint,
    u_buf: jobject,
    v_buf: jobject,
    uv_row_stride: jint,
    uv_pixel_stride: jint,
    rotation_deg: jint,
    out_array: jfloatArray,
) -> jint {
    if handle == 0 || env.is_null() || y_buf.is_null() || u_buf.is_null() || v_buf.is_null() {
        return -1;
    }

    let vtable = &*(*env);
    let (Some(get_addr), Some(get_cap), Some(get_len), Some(set_floats)) = (
        vtable.GetDirectBufferAddress,
        vtable.GetDirectBufferCapacity,
        vtable.GetArrayLength,
        vtable.SetFloatArrayRegion,
    ) else {
        return -2;
    };

    let y_ptr = get_addr(env, y_buf) as *const u8;
    let u_ptr = get_addr(env, u_buf) as *const u8;
    let v_ptr = get_addr(env, v_buf) as *const u8;
    if y_ptr.is_null() || u_ptr.is_null() || v_ptr.is_null() {
        return -3;
    }

    let y_cap = get_cap(env, y_buf).max(0) as usize;
    let u_cap = get_cap(env, u_buf).max(0) as usize;
    let v_cap = get_cap(env, v_buf).max(0) as usize;

    let y_slice = slice::from_raw_parts(y_ptr, y_cap);
    let u_slice = slice::from_raw_parts(u_ptr, u_cap);
    let v_slice = slice::from_raw_parts(v_ptr, v_cap);

    let engine = &mut *(handle as *mut AutoFrameEngine);
    let state = engine.process_yuv420(
        width.max(0) as usize,
        height.max(0) as usize,
        y_slice,
        y_row_stride.max(1) as usize,
        u_slice,
        v_slice,
        uv_row_stride.max(1) as usize,
        uv_pixel_stride.max(1) as usize,
        rotation_deg,
    );

    let mut packed = [0.0f32; 33]; // 8 header floats + up to 5 detections * 5 floats
    packed[0] = state.crop.x;
    packed[1] = state.crop.y;
    packed[2] = state.crop.width;
    packed[3] = state.crop.height;
    packed[4] = state.zoom;
    packed[5] = if state.tracking_locked { 1.0 } else { 0.0 };
    packed[6] = state.process_time_us as f32 / 1000.0;
    let det_count = state.detections.len().min(5);
    packed[7] = det_count as f32;

    for (i, det) in state.detections.iter().take(5).enumerate() {
        let base = 8 + i * 5;
        packed[base] = det.bbox.x;
        packed[base + 1] = det.bbox.y;
        packed[base + 2] = det.bbox.width;
        packed[base + 3] = det.bbox.height;
        packed[base + 4] = det.confidence;
    }

    let out_len = get_len(env, out_array).max(0) as usize;
    let write_len = out_len.min(packed.len()) as jsize;
    if write_len > 0 {
        set_floats(env, out_array, 0, write_len, packed.as_ptr());
    }

    0
}

/// Renders the auto-framed `crop` region from `YUV_420_888` into a direct `RGBA_8888` `ByteBuffer`
/// (`out_w * out_h * 4` bytes) for `MediaRecorder` video encoding.
#[no_mangle]
pub unsafe extern "C" fn Java_com_s21fe_autoframe_NativeAutoFramer_nativeRenderCroppedRgba(
    env: *mut JNIEnv,
    _class: jobject,
    width: jint,
    height: jint,
    y_buf: jobject,
    y_row_stride: jint,
    u_buf: jobject,
    v_buf: jobject,
    uv_row_stride: jint,
    uv_pixel_stride: jint,
    rotation_deg: jint,
    mirror_x: jint,
    crop_x: jfloat,
    crop_y: jfloat,
    crop_w: jfloat,
    crop_h: jfloat,
    out_rgba_buf: jobject,
    out_w: jint,
    out_h: jint,
) -> jint {
    if env.is_null()
        || y_buf.is_null()
        || u_buf.is_null()
        || v_buf.is_null()
        || out_rgba_buf.is_null()
    {
        return -1;
    }

    let vtable = &*(*env);
    let (Some(get_addr), Some(get_cap)) =
        (vtable.GetDirectBufferAddress, vtable.GetDirectBufferCapacity)
    else {
        return -2;
    };

    let y_ptr = get_addr(env, y_buf) as *const u8;
    let u_ptr = get_addr(env, u_buf) as *const u8;
    let v_ptr = get_addr(env, v_buf) as *const u8;
    let out_ptr = get_addr(env, out_rgba_buf) as *mut u8;
    if y_ptr.is_null() || u_ptr.is_null() || v_ptr.is_null() || out_ptr.is_null() {
        return -3;
    }

    let ow = out_w.max(1) as usize;
    let oh = out_h.max(1) as usize;
    let needed = ow * oh * 4;
    let out_cap = get_cap(env, out_rgba_buf).max(0) as usize;
    if out_cap < needed {
        return -4;
    }

    let y_slice = slice::from_raw_parts(y_ptr, get_cap(env, y_buf).max(0) as usize);
    let u_slice = slice::from_raw_parts(u_ptr, get_cap(env, u_buf).max(0) as usize);
    let v_slice = slice::from_raw_parts(v_ptr, get_cap(env, v_buf).max(0) as usize);
    let out_slice = slice::from_raw_parts_mut(out_ptr, needed);

    render_cropped_rgba_inner(
        width,
        height,
        y_slice,
        y_row_stride,
        u_slice,
        v_slice,
        uv_row_stride,
        uv_pixel_stride,
        rotation_deg,
        mirror_x != 0,
        crop_x,
        crop_y,
        crop_w,
        crop_h,
        out_slice,
        ow,
        oh,
    );

    0
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_cropped_rgba_inner(
    width: jint,
    height: jint,
    y_slice: &[u8],
    y_row_stride: jint,
    u_slice: &[u8],
    v_slice: &[u8],
    uv_row_stride: jint,
    uv_pixel_stride: jint,
    rotation_deg: jint,
    do_mirror: bool,
    crop_x: jfloat,
    crop_y: jfloat,
    crop_w: jfloat,
    crop_h: jfloat,
    out_slice: &mut [u8],
    ow: usize,
    oh: usize,
) {
    let src_w = width.max(2) as usize;
    let src_h = height.max(2) as usize;
    let yrs = y_row_stride.max(1) as usize;
    let uvrs = uv_row_stride.max(1) as usize;
    let uvps = uv_pixel_stride.max(1) as usize;
    let rot = ((rotation_deg % 360) + 360) % 360;

    // Determine upright source dimensions after sensor rotation.
    let (up_w, up_h) = if rot == 90 || rot == 270 {
        (src_h as f32, src_w as f32)
    } else {
        (src_w as f32, src_h as f32)
    };
    let src_aspect = up_w / up_h.max(1.0);
    let out_aspect = ow as f32 / oh.max(1) as f32;

    // Compute exact aspect-ratio-preserving base crop inside [0, 1] (zero stretching ever!).
    let (base_w, base_h) = if src_aspect > out_aspect {
        (out_aspect / src_aspect, 1.0)
    } else {
        (1.0, src_aspect / out_aspect)
    };

    // Apply virtual PTZ zoom from the caller's crop width, centered on the caller's crop center.
    let zoom = (1.0 / crop_w.clamp(0.05, 1.0)).max(1.0);
    let final_w = (base_w / zoom).clamp(0.05, base_w);
    let final_h = (base_h / zoom).clamp(0.05, base_h);

    let center_x = (crop_x + crop_w * 0.5).clamp(0.0, 1.0);
    let center_y = (crop_y + crop_h * 0.5).clamp(0.0, 1.0);

    let cx = (center_x - final_w * 0.5).clamp(0.0, (1.0 - final_w).max(0.0));
    let cy = (center_y - final_h * 0.5).clamp(0.0, (1.0 - final_h).max(0.0));
    let cw = final_w;
    let ch = final_h;

    for oy in 0..oh {
        let ny = (cy + (oy as f32 + 0.5) / oh as f32 * ch).clamp(0.0, 0.9999);
        let row_out = oy * ow * 4;
        for ox in 0..ow {
            // Mirror inside the crop window [0, 1] BEFORE applying cx/cw offset so
            // recorded front-camera video tracks the exact same direction as preview.
            let mut u = (ox as f32 + 0.5) / ow as f32;
            if do_mirror {
                u = 1.0 - u;
            }
            let nx = (cx + u * cw).clamp(0.0, 0.9999);

            let (sx_norm, sy_norm) = match rot {
                90 => (ny, 1.0 - nx),
                180 => (1.0 - nx, 1.0 - ny),
                270 => (1.0 - ny, nx),
                _ => (nx, ny),
            };

            // Pixel-center mapping so bilinear interpolation has zero half-pixel shift.
            let fx = (sx_norm * src_w as f32 - 0.5).clamp(0.0, (src_w - 1) as f32);
            let fy = (sy_norm * src_h as f32 - 0.5).clamp(0.0, (src_h - 1) as f32);
            let x0 = fx as usize;
            let y0 = fy as usize;
            let x1 = (x0 + 1).min(src_w - 1);
            let y1 = (y0 + 1).min(src_h - 1);
            let wx = ((fx - x0 as f32) * 256.0) as i32;
            let wy = ((fy - y0 as f32) * 256.0) as i32;
            let inv_wx = 256 - wx;
            let inv_wy = 256 - wy;

            // Bilinear luma (Y) interpolation keeps zoomed & panning frames razor sharp.
            let y00 = y_slice.get(y0 * yrs + x0).copied().unwrap_or(0) as i32;
            let y10 = y_slice.get(y0 * yrs + x1).copied().unwrap_or(y00 as u8) as i32;
            let y01 = y_slice.get(y1 * yrs + x0).copied().unwrap_or(y00 as u8) as i32;
            let y11 = y_slice.get(y1 * yrs + x1).copied().unwrap_or(y00 as u8) as i32;
            let top = y00 * inv_wx + y10 * wx;
            let bot = y01 * inv_wx + y11 * wx;
            let y_val = (top * inv_wy + bot * wy + 32768) >> 16;

            let sx = (x0 + ((wx >= 128) as usize)).min(src_w - 1);
            let sy = (y0 + ((wy >= 128) as usize)).min(src_h - 1);
            let uv_idx = (sy >> 1) * uvrs + (sx >> 1) * uvps;
            let cb = *u_slice.get(uv_idx).unwrap_or(&128) as i32 - 128;
            let cr = *v_slice.get(uv_idx).unwrap_or(&128) as i32 - 128;

            // BT.601 fixed-point YCbCr -> RGBA
            let r = (y_val + ((1436 * cr) >> 10)).clamp(0, 255) as u8;
            let g = (y_val - ((352 * cb + 731 * cr) >> 10)).clamp(0, 255) as u8;
            let b = (y_val + ((1815 * cb) >> 10)).clamp(0, 255) as u8;

            let p = row_out + ox * 4;
            out_slice[p] = r;
            out_slice[p + 1] = g;
            out_slice[p + 2] = b;
            out_slice[p + 3] = 255;
        }
    }
}
