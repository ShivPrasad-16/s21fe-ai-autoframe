//! Virtual PTZ (ePTZ) auto-framing controller — Sony ZV-E1 & Samsung Auto Framing style.
//!
//! Translates detected face/person/object boxes into a smooth, cinematic crop window:
//! - Zooms the virtual lens according to `CropTightness` (Close / Medium / Wide).
//! - Smoothly pans and tilts with rule-of-thirds headroom using `TrackingSpeed`.
//! - Widens automatically for multiple people in `Group` mode.
//! - Uses a tiny deadzone + hold-on-loss so footage looks like a real camera operator.

use crate::types::{CropTightness, Detection, FramingConfig, FramingMode, Rect};

pub struct AutoFramer {
    config: FramingConfig,
    current_crop: Rect,
    target_crop: Rect,
    frames_without_subject: u32,
    /// Normalized anchor used to stick to a user-selected person when multiple faces appear.
    preferred_anchor: Option<(f32, f32)>,
}

impl AutoFramer {
    pub fn new(config: FramingConfig) -> Self {
        Self {
            config,
            current_crop: Rect::FULL_FRAME,
            target_crop: Rect::FULL_FRAME,
            frames_without_subject: 0,
            preferred_anchor: None,
        }
    }

    pub fn set_config(&mut self, config: FramingConfig) {
        self.config = config;
    }

    pub fn config(&self) -> FramingConfig {
        self.config
    }

    pub fn set_preferred_anchor(&mut self, anchor: Option<(f32, f32)>) {
        self.preferred_anchor = anchor;
    }

    pub fn reset(&mut self) {
        self.current_crop = Rect::FULL_FRAME;
        self.target_crop = Rect::FULL_FRAME;
        self.frames_without_subject = 0;
        self.preferred_anchor = None;
    }

    /// Updates the virtual camera crop for the current frame's detections.
    /// Returns `(smoothed_crop, zoom_factor, tracking_locked)`.
    pub fn update(&mut self, detections: &[Detection]) -> (Rect, f32, bool) {
        let tracking_locked = !detections.is_empty();

        if tracking_locked {
            self.frames_without_subject = 0;
            let desired = self.compute_desired_crop(detections);

            // Hysteresis deadzone: ignore tiny sensor/breathing jitter.
            let (cur_cx, cur_cy) = self.target_crop.center();
            let (des_cx, des_cy) = desired.center();
            let center_shift = ((des_cx - cur_cx).powi(2) + (des_cy - cur_cy).powi(2)).sqrt();
            let size_shift = (desired.width - self.target_crop.width).abs();

            if center_shift > self.config.deadzone || size_shift > self.config.deadzone * 1.8 {
                self.target_crop = desired;
            }
        } else {
            self.frames_without_subject = self.frames_without_subject.saturating_add(1);
            if self.frames_without_subject > self.config.hold_frames {
                // Smoothly pull back out to full wide frame when nobody is in view.
                self.target_crop = Rect::FULL_FRAME;
                self.preferred_anchor = None;
            }
        }

        // Critically-damped adaptive smoothing driven by `TrackingSpeed`.
        let (base_pan_alpha, base_zoom_alpha) = self.config.speed.alphas();
        let (c_cx, c_cy) = self.current_crop.center();
        let (t_cx, t_cy) = self.target_crop.center();
        let dist = ((t_cx - c_cx).powi(2) + (t_cy - c_cy).powi(2)).sqrt();

        // Speed up smoothly if subject moves far from center so they don't leave the frame.
        let pan_alpha = (base_pan_alpha + dist * 0.45).clamp(0.04, 0.72);
        let zoom_dist = (self.target_crop.width - self.current_crop.width).abs();
        let zoom_alpha = (base_zoom_alpha + zoom_dist * 0.25).clamp(0.03, 0.45);

        let cur_size = self.current_crop.width;
        let tgt_size = self.target_crop.width;
        let new_size = lerp(cur_size, tgt_size, zoom_alpha).clamp(
            1.0 / self.config.max_zoom.max(1.0),
            1.0 / self.config.min_zoom.max(1.0),
        );

        let new_cx = lerp(c_cx, t_cx, pan_alpha);
        let new_cy = lerp(c_cy, t_cy, pan_alpha);

        self.current_crop = Rect::new(
            new_cx - new_size * 0.5,
            new_cy - new_size * 0.5,
            new_size,
            new_size,
        )
        .clamp_unit();

        let zoom = (1.0 / self.current_crop.width.max(0.05))
            .clamp(self.config.min_zoom, self.config.max_zoom);

        (self.current_crop, zoom, tracking_locked)
    }

    fn pick_primary_subject(&mut self, detections: &[Detection]) -> Rect {
        if let Some((ax, ay)) = self.preferred_anchor {
            if let Some(best) = detections.iter().min_by(|a, b| {
                let (acx, acy) = a.bbox.center();
                let (bcx, bcy) = b.bbox.center();
                let da = (acx - ax).powi(2) + (acy - ay).powi(2);
                let db = (bcx - ax).powi(2) + (bcy - ay).powi(2);
                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
            }) {
                self.preferred_anchor = Some(best.bbox.center());
                return best.bbox;
            }
        }

        // Otherwise choose largest + most confident subject.
        let chosen = detections
            .iter()
            .max_by(|a, b| {
                let sa = a.bbox.area().sqrt() * 0.65 + a.confidence * 0.35 + a.motion_score * 0.15;
                let sb = b.bbox.area().sqrt() * 0.65 + b.confidence * 0.35 + b.motion_score * 0.15;
                sa.partial_cmp(&sb).unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap_or(&detections[0]);
        chosen.bbox
    }

    fn compute_desired_crop(&mut self, detections: &[Detection]) -> Rect {
        let max_z = self.config.max_zoom.max(1.0);
        let min_z = self.config.min_zoom.max(1.0);

        if self.config.mode == FramingMode::Group && detections.len() >= 2 {
            // Frame ALL detected people together with breathing room.
            let mut u = detections[0].bbox;
            for d in detections.iter().skip(1) {
                if d.confidence >= 0.25 {
                    u = u.union(&d.bbox);
                }
            }
            let raw_size = (u.width * 1.48).max(u.height * 1.85).max(0.35);
            let min_crop = 1.0 / max_z;
            let max_crop = 1.0 / min_z;
            let crop_size = raw_size.clamp(min_crop, max_crop);
            let (cx, cy) = u.center();
            return Rect::new(cx - crop_size * 0.5, cy - crop_size * 0.42, crop_size, crop_size)
                .clamp_unit();
        }

        let subject_box = self.pick_primary_subject(detections);

        // Tightness defines the target crop scale & minimum zoom headroom so the lens visibly
        // zooms in and smoothly follows the person's movement.
        let (tight_zoom_floor, tight_zoom_ceil, face_fill_ratio, headroom): (f32, f32, f32, f32) =
            match self.config.tightness {
                CropTightness::Close => (1.85, max_z.min(2.8), 0.34, 0.34),
                CropTightness::Medium => (1.48, max_z.min(2.3), 0.24, 0.36),
                CropTightness::Wide => (1.24, max_z.min(1.8), 0.17, 0.38),
            };

        let mode_scale = match self.config.mode {
            FramingMode::Solo => 1.0,
            FramingMode::Presenter => 1.15, // slightly wider for hand gestures / presenting objects
            FramingMode::Group => 1.25,
        };

        // Compute ideal crop size from face/subject height so the subject fills the target ratio.
        let subject_span = subject_box.height.max(subject_box.width * 0.9).max(0.06);
        let desired_crop = (subject_span / face_fill_ratio) * mode_scale;

        let min_crop = 1.0 / tight_zoom_ceil.max(1.0);
        let max_crop = 1.0 / tight_zoom_floor.min(max_z).max(min_z);
        let crop_size = desired_crop.clamp(min_crop.min(max_crop), max_crop);

        let (cx, cy) = subject_box.center();
        let crop_x = cx - crop_size * 0.5;
        let crop_y = cy - crop_size * headroom;

        Rect::new(crop_x, crop_y, crop_size, crop_size).clamp_unit()
    }
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
