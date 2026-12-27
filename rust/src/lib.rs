//! `autoframe_core` — Real-time AI Auto-Framing (ePTZ) engine in pure Rust for Samsung Galaxy S21 FE.

pub mod detector;
pub mod framer;
pub mod jni_bridge;
pub mod tracker;
pub mod types;

use std::time::Instant;

use detector::SubjectDetector;
use framer::AutoFramer;
use tracker::TargetTracker;
use types::{Detection, FramingConfig, FramingState};

/// High-level engine combining neural/external face detections, tap-to-lock object tracking,
/// fallback motion detection, and Sony/Samsung-style ePTZ auto-framing.
pub struct AutoFrameEngine {
    detector: SubjectDetector,
    framer: AutoFramer,
    tracker: TargetTracker,
}

impl AutoFrameEngine {
    pub fn new(config: FramingConfig) -> Self {
        Self {
            detector: SubjectDetector::new(),
            framer: AutoFramer::new(config),
            tracker: TargetTracker::new(),
        }
    }

    pub fn set_config(&mut self, config: FramingConfig) {
        self.framer.set_config(config);
    }

    pub fn config(&self) -> FramingConfig {
        self.framer.config()
    }

    pub fn reset(&mut self) {
        self.detector.reset();
        self.framer.reset();
        self.tracker.clear();
    }

    /// Selects the closest detected person to `(norm_x, norm_y)` for sticky multi-person lock.
    pub fn select_person_anchor(&mut self, norm_x: f32, norm_y: f32) {
        self.tracker.clear();
        self.framer
            .set_preferred_anchor(Some((norm_x.clamp(0.0, 1.0), norm_y.clamp(0.0, 1.0))));
    }

    /// Locks visual appearance tracking onto whatever object/person is at `(norm_x, norm_y)`.
    pub fn lock_target_at(&mut self, norm_x: f32, norm_y: f32) {
        self.framer.set_preferred_anchor(None);
        let (gw, gh) = self.detector.grid_dims();
        let (luma, cb, cr, _) = self.detector.grids();
        self.tracker.lock_at(
            norm_x.clamp(0.0, 1.0),
            norm_y.clamp(0.0, 1.0),
            gw,
            gh,
            luma,
            cb,
            cr,
        );
    }

    pub fn clear_target_lock(&mut self) {
        self.tracker.clear();
        self.framer.set_preferred_anchor(None);
    }

    pub fn is_target_locked(&self) -> bool {
        self.tracker.is_locked()
    }

    /// Updates framing using external neural detections (e.g. ML Kit Face Detection).
    /// Returns smoothed ePTZ crop, zoom, and active detections.
    pub fn update_with_detections(&mut self, detections: Vec<Detection>) -> FramingState {
        let start = Instant::now();
        let (crop, zoom, tracking_locked) = self.framer.update(&detections);
        let process_time_us = start.elapsed().as_micros() as u64;

        FramingState {
            crop,
            zoom,
            tracking_locked,
            process_time_us,
            detections,
        }
    }

    /// Processes one `YUV_420_888` camera frame using the built-in Rust detector/tracker.
    #[allow(clippy::too_many_arguments)]
    pub fn process_yuv420(
        &mut self,
        width: usize,
        height: usize,
        y_plane: &[u8],
        y_row_stride: usize,
        u_plane: &[u8],
        v_plane: &[u8],
        uv_row_stride: usize,
        uv_pixel_stride: usize,
        rotation_deg: i32,
    ) -> FramingState {
        let start = Instant::now();
        self.detector.update_grids_yuv420(
            width,
            height,
            y_plane,
            y_row_stride,
            u_plane,
            v_plane,
            uv_row_stride,
            uv_pixel_stride,
            rotation_deg,
        );

        let detections = if self.tracker.is_locked() {
            let (gw, gh) = self.detector.grid_dims();
            let (luma, cb, cr, motion) = self.detector.grids();
            match self.tracker.track(gw, gh, luma, cb, cr, motion) {
                Some(det) => vec![det],
                None => Vec::new(),
            }
        } else {
            self.detector.detect_from_grids()
        };

        let (crop, zoom, tracking_locked) = self.framer.update(&detections);
        let process_time_us = start.elapsed().as_micros() as u64;

        FramingState {
            crop,
            zoom,
            tracking_locked,
            process_time_us,
            detections,
        }
    }

    /// Updates only the internal YCbCr grids (used when ML Kit drives auto-framing so tap-to-lock
    /// on non-face objects always has a fresh frame ready!).
    #[allow(clippy::too_many_arguments)]
    pub fn refresh_grids_yuv420(
        &mut self,
        width: usize,
        height: usize,
        y_plane: &[u8],
        y_row_stride: usize,
        u_plane: &[u8],
        v_plane: &[u8],
        uv_row_stride: usize,
        uv_pixel_stride: usize,
        rotation_deg: i32,
    ) {
        self.detector.update_grids_yuv420(
            width,
            height,
            y_plane,
            y_row_stride,
            u_plane,
            v_plane,
            uv_row_stride,
            uv_pixel_stride,
            rotation_deg,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{CropTightness, Detection, FramingMode, Rect, TrackingSpeed};

    fn make_synthetic_yuv_with_face(
        width: usize,
        height: usize,
        face_x: usize,
        face_y: usize,
        face_w: usize,
        face_h: usize,
    ) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let mut y = vec![70u8; width * height];
        let uv_w = width / 2;
        let uv_h = height / 2;
        let mut u = vec![145u8; uv_w * uv_h];
        let mut v = vec![110u8; uv_w * uv_h];

        for py in face_y..(face_y + face_h).min(height) {
            let rel_y = (py - face_y) as f32 / face_h as f32;
            let luma = if (0.25..=0.42).contains(&rel_y) {
                110u8
            } else {
                175u8
            };
            for px in face_x..(face_x + face_w).min(width) {
                y[py * width + px] = luma;
                let uv_idx = (py / 2) * uv_w + (px / 2);
                u[uv_idx] = 105;
                v[uv_idx] = 152;
            }
        }
        (y, u, v)
    }

    #[test]
    fn detects_subject_and_zooms_smoothly() {
        let w = 320;
        let h = 240;
        let (y, u, v) = make_synthetic_yuv_with_face(w, h, 200, 60, 56, 68);

        let mut engine = AutoFrameEngine::new(FramingConfig {
            mode: FramingMode::Solo,
            tightness: CropTightness::Medium,
            speed: TrackingSpeed::Fast,
            ..FramingConfig::default()
        });

        let mut last_state = None;
        for _ in 0..15 {
            last_state = Some(engine.process_yuv420(w, h, &y, w, &u, &v, w / 2, 1, 0));
        }

        let state = last_state.unwrap();
        assert!(state.tracking_locked, "Expected subject lock");
        assert!(
            state.zoom > 1.2,
            "Expected virtual zoom > 1.2, got {}",
            state.zoom
        );
        let (cx, _) = state.crop.center();
        assert!(
            cx > 0.55,
            "Expected crop panned right toward subject, got cx={cx}"
        );
    }

    #[test]
    fn group_mode_frames_multiple_subjects() {
        let mut framer = AutoFramer::new(FramingConfig {
            mode: FramingMode::Group,
            speed: TrackingSpeed::Fast,
            deadzone: 0.0,
            ..FramingConfig::default()
        });

        let dets = vec![
            Detection {
                bbox: Rect::new(0.10, 0.30, 0.14, 0.18),
                confidence: 0.95,
                motion_score: 0.0,
            },
            Detection {
                bbox: Rect::new(0.75, 0.32, 0.14, 0.18),
                confidence: 0.95,
                motion_score: 0.0,
            },
        ];

        let mut crop = Rect::FULL_FRAME;
        for _ in 0..25 {
            let (c, _, locked) = framer.update(&dets);
            assert!(locked);
            crop = c;
        }
        assert!(
            crop.width > 0.80,
            "Group crop should stay wide enough for both subjects: {}",
            crop.width
        );
    }

    #[test]
    fn close_tightness_zooms_more_than_wide() {
        let face = vec![Detection {
            bbox: Rect::new(0.60, 0.28, 0.14, 0.16),
            confidence: 0.98,
            motion_score: 0.0,
        }];

        let mut close_framer = AutoFramer::new(FramingConfig {
            mode: FramingMode::Solo,
            tightness: CropTightness::Close,
            speed: TrackingSpeed::Fast,
            ..FramingConfig::default()
        });
        let mut wide_framer = AutoFramer::new(FramingConfig {
            mode: FramingMode::Solo,
            tightness: CropTightness::Wide,
            speed: TrackingSpeed::Fast,
            ..FramingConfig::default()
        });

        let mut close_z = 1.0;
        let mut wide_z = 1.0;
        for _ in 0..30 {
            close_z = close_framer.update(&face).1;
            wide_z = wide_framer.update(&face).1;
        }
        assert!(
            close_z > wide_z + 0.3,
            "Expected Close zoom ({close_z}) > Wide zoom ({wide_z}) + 0.3"
        );
    }

    #[test]
    fn resets_to_full_frame_after_hold_expires() {
        let mut framer = AutoFramer::new(FramingConfig {
            hold_frames: 2,
            speed: TrackingSpeed::Fast,
            ..FramingConfig::default()
        });
        let dets = vec![Detection {
            bbox: Rect::new(0.4, 0.4, 0.15, 0.18),
            confidence: 0.95,
            motion_score: 0.0,
        }];
        for _ in 0..10 {
            framer.update(&dets);
        }
        let mut zoom = 2.0;
        for _ in 0..35 {
            let (_, z, _) = framer.update(&[]);
            zoom = z;
        }
        assert!(
            zoom < 1.1,
            "Expected zoom to return near 1.0 after hold, got {zoom}"
        );
    }

    #[test]
    fn mirrored_crop_stays_inside_crop_window() {
        // 4x2 image: left half (x=0,1) is WHITE (Y=255), right half (x=2,3) is BLACK (Y=0).
        // Crop selects strictly the LEFT half [0.0..0.5].
        // With do_mirror = true, every output pixel MUST still be WHITE (inside the crop),
        // NOT BLACK (the opposite half of the frame).
        let w = 4usize;
        let h = 2usize;
        let y = vec![255u8, 255, 0, 0, 255, 255, 0, 0];
        let u = vec![128u8; 2];
        let v = vec![128u8; 2];
        let mut out = vec![0u8; 4 * 2 * 4];

        jni_bridge::render_cropped_rgba_inner(
            w as i32, h as i32, &y, w as i32, &u, &v, 2, 1, 0, true, 0.0, 0.0, 0.5, 1.0,
            &mut out, 4, 2,
        );

        for px in out.chunks_exact(4) {
            assert!(px[0] > 200 && px[1] > 200 && px[2] > 200, "Expected mirrored crop pixel to stay white, got {:?}", px);
        }
    }

    #[test]
    fn aspect_locked_crop_crops_instead_of_stretching() {
        // 4x4 square upright frame with WHITE center stripe (x=1,2) and BLACK outer stripes (x=0,3).
        // Rendering into a tall 2x4 (1:2) output at zoom=1.0 MUST center-crop x in [0.25..0.75],
        // so every output pixel is WHITE (no horizontal squishing of the BLACK borders!).
        let w = 4usize;
        let h = 4usize;
        let mut y = vec![0u8; w * h];
        for row in 0..h {
            y[row * w + 1] = 255;
            y[row * w + 2] = 255;
        }
        let u = vec![128u8; 4];
        let v = vec![128u8; 4];
        let mut out = vec![0u8; 2 * 4 * 4];

        jni_bridge::render_cropped_rgba_inner(
            w as i32, h as i32, &y, w as i32, &u, &v, 2, 1, 0, false, 0.0, 0.0, 1.0, 1.0,
            &mut out, 2, 4,
        );

        for px in out.chunks_exact(4) {
            assert!(px[0] > 200, "Expected aspect-locked vertical crop to exclude black outer bars, got {:?}", px);
        }
    }
}
