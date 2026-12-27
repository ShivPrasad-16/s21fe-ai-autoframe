//! Virtual PTZ (Pan-Tilt-Zoom) auto-framing controller.
//!
//! Translates raw subject detections into a smooth, cinematic crop rectangle
//! with headroom preservation, hysteresis deadzone, and graceful hold-on-loss.

use crate::types::{Detection, FramingConfig, FramingMode, Rect};

pub struct AutoFramer {
    config: FramingConfig,
    current_crop: Rect,
    target_crop: Rect,
    frames_without_subject: u32,
}

impl AutoFramer {
    pub fn new(config: FramingConfig) -> Self {
        Self {
            config,
            current_crop: Rect::FULL_FRAME,
            target_crop: Rect::FULL_FRAME,
            frames_without_subject: 0,
        }
    }

    pub fn set_config(&mut self, config: FramingConfig) {
        self.config = config;
    }

    pub fn config(&self) -> FramingConfig {
        self.config
    }

    pub fn reset(&mut self) {
        self.current_crop = Rect::FULL_FRAME;
        self.target_crop = Rect::FULL_FRAME;
        self.frames_without_subject = 0;
    }

    /// Updates the virtual camera crop for the current frame's detections.
    /// Returns `(smoothed_crop, zoom_factor, tracking_locked)`.
    pub fn update(&mut self, detections: &[Detection]) -> (Rect, f32, bool) {
        let tracking_locked = !detections.is_empty();

        if tracking_locked {
            self.frames_without_subject = 0;
            let desired = self.compute_desired_crop(detections);

            // Hysteresis deadzone: ignore tiny subject jitter.
            let (cur_cx, cur_cy) = self.target_crop.center();
            let (des_cx, des_cy) = desired.center();
            let center_shift = ((des_cx - cur_cx).powi(2) + (des_cy - cur_cy).powi(2)).sqrt();
            let size_shift = (desired.width - self.target_crop.width).abs();

            if center_shift > self.config.deadzone || size_shift > self.config.deadzone * 1.5 {
                self.target_crop = desired;
            }
        } else {
            self.frames_without_subject = self.frames_without_subject.saturating_add(1);
            if self.frames_without_subject > self.config.hold_frames {
                // Gently return to full wide view.
                self.target_crop = Rect::FULL_FRAME;
            }
        }

        // Exponentially damped smoothing (faster response when panning larger distances).
        let base_alpha = (1.0 - self.config.smoothing).clamp(0.03, 0.90);
        let (c_cx, c_cy) = self.current_crop.center();
        let (t_cx, t_cy) = self.target_crop.center();
        let dist = ((t_cx - c_cx).powi(2) + (t_cy - c_cy).powi(2)).sqrt();
        let adaptive_alpha = (base_alpha + dist * 0.35).clamp(0.03, 0.85);

        self.current_crop = Rect::new(
            lerp(self.current_crop.x, self.target_crop.x, adaptive_alpha),
            lerp(self.current_crop.y, self.target_crop.y, adaptive_alpha),
            lerp(
                self.current_crop.width,
                self.target_crop.width,
                adaptive_alpha * 0.75,
            ),
            lerp(
                self.current_crop.height,
                self.target_crop.height,
                adaptive_alpha * 0.75,
            ),
        )
        .clamp_unit();

        let zoom = (1.0 / self.current_crop.width.max(0.05))
            .clamp(self.config.min_zoom, self.config.max_zoom);

        (self.current_crop, zoom, tracking_locked)
    }

    fn compute_desired_crop(&self, detections: &[Detection]) -> Rect {
        let subject_box = match self.config.mode {
            FramingMode::Solo => detections[0].bbox,
            FramingMode::Group => {
                let mut u = detections[0].bbox;
                for d in detections.iter().skip(1) {
                    if d.confidence >= 0.38 {
                        u = u.union(&d.bbox);
                    }
                }
                u
            }
            FramingMode::Presenter => {
                // Prefer the subject with highest combined confidence + motion.
                detections
                    .iter()
                    .max_by(|a, b| {
                        let sa = a.confidence + a.motion_score * 0.5;
                        let sb = b.confidence + b.motion_score * 0.5;
                        sa.partial_cmp(&sb).unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .map(|d| d.bbox)
                    .unwrap_or(detections[0].bbox)
            }
        };

        // Expand around face/subject to include shoulders & breathing room.
        let zoom_margin = match self.config.mode {
            FramingMode::Solo => 2.7,
            FramingMode::Group => 2.0,
            FramingMode::Presenter => 3.2,
        };

        let raw_size = (subject_box.width.max(subject_box.height) * zoom_margin).max(1e-3);
        let min_crop = 1.0 / self.config.max_zoom.max(1.0);
        // Solo/Presenter maintain >= 1.35x virtual zoom so pan/tilt has headroom; Group can widen to 1.0x.
        let mode_min_zoom = match self.config.mode {
            FramingMode::Group => self.config.min_zoom.max(1.0),
            FramingMode::Solo | FramingMode::Presenter => self.config.min_zoom.max(1.35),
        };
        let tracking_min_zoom = mode_min_zoom.min(self.config.max_zoom);
        let max_crop = 1.0 / tracking_min_zoom;
        let crop_size = raw_size.clamp(min_crop, max_crop);

        let (cx, cy) = subject_box.center();
        let crop_x = cx - crop_size * 0.5;
        // Apply rule-of-thirds headroom: place face center at `headroom_ratio` from top of crop.
        let crop_y = cy - crop_size * self.config.headroom_ratio;

        Rect::new(crop_x, crop_y, crop_size, crop_size).clamp_unit()
    }
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
