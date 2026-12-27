//! `autoframe_core` — Real-time AI Auto-Framing engine in pure Rust for Samsung Galaxy S21 FE.

pub mod detector;
pub mod framer;
pub mod jni_bridge;
pub mod tracker;
pub mod types;

use std::time::Instant;

use detector::SubjectDetector;
use framer::AutoFramer;
use tracker::TargetTracker;
use types::{FramingConfig, FramingState};

/// High-level engine combining real-time subject detection, tap-to-lock tracking, and virtual PTZ auto-framing.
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

    /// Locks tracking onto whatever person or object is at upright normalized `(norm_x, norm_y)`.
    pub fn lock_target_at(&mut self, norm_x: f32, norm_y: f32) {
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
    }

    pub fn is_target_locked(&self) -> bool {
        self.tracker.is_locked()
    }

    /// Processes one `YUV_420_888` camera frame and returns the smoothed framing state.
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Detection, FramingMode, Rect};

    fn make_synthetic_yuv_with_face(
        width: usize,
        height: usize,
        face_x: usize,
        face_y: usize,
        face_w: usize,
        face_h: usize,
    ) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        // Cool blue-gray background (non-skin).
        let mut y = vec![70u8; width * height];
        let uv_w = width / 2;
        let uv_h = height / 2;
        let mut u = vec![145u8; uv_w * uv_h];
        let mut v = vec![110u8; uv_w * uv_h];

        // Paint a synthetic skin-tone face with darker eye band.
        for py in face_y..(face_y + face_h).min(height) {
            let rel_y = (py - face_y) as f32 / face_h as f32;
            let luma = if (0.25..=0.42).contains(&rel_y) {
                110u8 // eye/brow band
            } else {
                175u8 // cheeks/forehead
            };
            for px in face_x..(face_x + face_w).min(width) {
                y[py * width + px] = luma;
                let uv_idx = (py / 2) * uv_w + (px / 2);
                u[uv_idx] = 105; // Cb skin center
                v[uv_idx] = 152; // Cr skin center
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
            smoothing: 0.5,
            ..FramingConfig::default()
        });

        let mut last_state = None;
        for _ in 0..12 {
            last_state = Some(engine.process_yuv420(w, h, &y, w, &u, &v, w / 2, 1, 0));
        }

        let state = last_state.unwrap();
        assert!(state.tracking_locked, "Expected subject lock");
        assert!(state.zoom > 1.05, "Expected virtual zoom > 1.05, got {}", state.zoom);
        let (cx, _) = state.crop.center();
        assert!(cx > 0.55, "Expected crop panned right toward subject, got cx={cx}");
    }

    #[test]
    fn group_mode_frames_multiple_subjects() {
        let mut framer = AutoFramer::new(FramingConfig {
            mode: FramingMode::Group,
            smoothing: 0.1,
            deadzone: 0.0,
            ..FramingConfig::default()
        });

        let dets = vec![
            Detection {
                bbox: Rect::new(0.15, 0.30, 0.14, 0.18),
                confidence: 0.85,
                motion_score: 0.1,
            },
            Detection {
                bbox: Rect::new(0.70, 0.32, 0.14, 0.18),
                confidence: 0.82,
                motion_score: 0.1,
            },
        ];

        let mut crop = Rect::FULL_FRAME;
        for _ in 0..15 {
            let (c, _, locked) = framer.update(&dets);
            assert!(locked);
            crop = c;
        }
        assert!(crop.width > 0.75, "Group crop should stay wide enough for both subjects: {}", crop.width);
    }

    #[test]
    fn resets_to_full_frame_after_hold_expires() {
        let mut framer = AutoFramer::new(FramingConfig {
            hold_frames: 2,
            smoothing: 0.2,
            ..FramingConfig::default()
        });
        let dets = vec![Detection {
            bbox: Rect::new(0.4, 0.4, 0.15, 0.18),
            confidence: 0.9,
            motion_score: 0.0,
        }];
        for _ in 0..5 {
            framer.update(&dets);
        }
        let mut zoom = 2.0;
        for _ in 0..20 {
            let (_, z, _) = framer.update(&[]);
            zoom = z;
        }
        assert!(zoom < 1.1, "Expected zoom to return near 1.0 after hold, got {zoom}");
    }
}
